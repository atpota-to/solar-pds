//! Whoever asks for a large answer and then does not read it holds a place
//! only while nobody else wants it. A listing may be a megabyte, more than
//! the kernel keeps for a connection, so its writer waits for the reader. With
//! such a reader in every place, everybody else was turned away.
//!
//! A proxy in front that takes answers in whole and hands them on at the
//! reader's own pace hides this, and not every proxy does.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_server::Limits;
use space_support::{Person, Server, World, start_with};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const HOST: &str = "one.test";

/// Fewer places than usual, so that the test needs fewer connections.
const PLACES: usize = 16;

/// A server with a public listing of about a megabyte, and what to ask for it.
fn with_much_to_read() -> (Server, String) {
    let world = World::new();
    let ann = Person::new("ann", HOST);
    let limits = Limits {
        max_connections: PLACES,
        ..Limits::default()
    };
    let server = start_with(&world, HOST, &[&ann], limits, &[]);
    let auth = server.app_password(&ann);
    let headers = format!("{auth}Content-Type: application/json\r\n");
    let write = json!({
        "$type": "com.atproto.repo.applyWrites#create",
        "collection": "com.example.big",
        "value": {"text": "x".repeat(14_000)},
    });
    let body = json!({"repo": ann.did, "writes": vec![write; 45]}).to_string();
    // More than one write may bring.
    for _ in 0..2 {
        let reply = server.ask("POST", "com.atproto.repo.applyWrites", &headers, &body);
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    let all = format!(
        "/xrpc/com.atproto.repo.listRecords?repo={}&collection=com.example.big&limit=100",
        ann.did
    );
    (server, all)
}

/// Asks for something and leaves the answer where it is. A server with no place
/// may have closed the connection before the question is out.
fn ask(server: &Server, target: &str) -> std::io::Result<TcpStream> {
    let mut stream = TcpStream::connect(server.address)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(stream, "GET {target} HTTP/1.1\r\nHost: {HOST}\r\n\r\n")?;
    Ok(stream)
}

/// How many of so many who come at once are answered.
fn answered(server: &Server, visitors: usize) -> usize {
    let visit = || {
        let mut start = [0; 12];
        ask(server, "/xrpc/com.atproto.server.describeServer")
            .and_then(|mut stream| stream.read_exact(&mut start))
            .is_ok_and(|()| &start == b"HTTP/1.1 200")
    };
    std::thread::scope(|scope| {
        let all: Vec<_> = (0..visitors).map(|_| scope.spawn(visit)).collect();
        all.into_iter()
            .map(|one| one.join().unwrap())
            .filter(|was| *was)
            .count()
    })
}

#[test]
fn readers_who_take_nothing_in_every_place_turn_nobody_away_for_long() {
    let (server, all) = with_much_to_read();
    let began = Instant::now();
    let readers: Vec<TcpStream> = (0..PLACES).map(|_| ask(&server, &all).unwrap()).collect();
    // How soon each of them is known to take nothing depends on the machine.
    // The time that an answer may take at the longest would be half a minute.
    while answered(&server, 8) < 8 {
        assert!(began.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(readers);
}

/// Connections that say nothing take every place, and there are always new ones
/// for the oldest to give way to, so that none has waited for long. Whoever
/// takes an answer at a hundred kilobytes a second gets all of it all the same.
#[test]
fn a_steady_reader_gets_all_of_it_while_a_crowd_comes_and_goes() {
    const A_SECOND: usize = 100 * 1024;
    let (server, all) = with_much_to_read();
    let whole = server.ask("GET", all.trim_start_matches("/xrpc/"), "", "");
    let mut steady = ask(&server, &all).unwrap();
    let is_over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let mut mine = VecDeque::new();
                while !is_over.load(Ordering::Relaxed) {
                    mine.extend(TcpStream::connect(server.address));
                    if mine.len() > 10 {
                        mine.pop_front();
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            });
        }
        let began = Instant::now();
        let mut taken = 0;
        let mut piece = vec![0; A_SECOND / 20];
        while taken < whole.body.len() {
            match steady.read(&mut piece) {
                Ok(n) if n > 0 => taken += n,
                _ => break,
            }
            let due = Duration::from_secs_f64(taken as f64 / A_SECOND as f64);
            std::thread::sleep(due.saturating_sub(began.elapsed()));
        }
        is_over.store(true, Ordering::Relaxed);
        // All but the last of it, since the head is counted with it.
        assert!(taken >= whole.body.len(), "it ended after {taken} bytes");
    });
}
