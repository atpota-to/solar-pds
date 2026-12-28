//! Memory is set aside for the exports that are being sent, of which there are four at the
//! most, and not for whoever else asks for a repo. There are more connections than that, and
//! their clients need not take the answers.
//!
//! This is the only test in its file, since it looks at the memory of the whole program.
//! That is read from /proc, so on Linux alone.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod exports_support;

use exports_support::{DID, HOST, Server, large_posts, start};
use socket2::{Domain, Socket, Type};
use solarpds_server::Limits;
use solarpds_testkit::run::patience;
use std::io::Write;
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// How many clients there are who take none of their answers.
const CLIENTS: usize = 60;

/// The memory that this program has now, in KiB.
fn memory() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with("VmRSS"));
    let number = line.unwrap().split_whitespace().nth(1).unwrap();
    number.parse().unwrap()
}

/// What waits in the kernel at the server's end of each connection, as Linux shows it: the
/// bytes to be sent and those to be read, both in hexadecimal.
fn queues(server: &Server) -> Vec<String> {
    let port = format!(":{:04X}", server.address.port());
    let table = std::fs::read_to_string("/proc/self/net/tcp").unwrap();
    let lines = table.lines().map(|line| line.split_whitespace().collect());
    let ours = lines.filter(|line: &Vec<&str>| line[1].ends_with(&port) && line[3] == "01");
    ours.map(|line| line[4].to_owned()).collect()
}

/// Clients who send the same request over and over and read nothing, until the server waits
/// for each of them to take an answer, and so reads no more requests either.
fn who_take_nothing(server: &Server, request: &str) -> Vec<TcpStream> {
    let requests = request.repeat(6000).into_bytes();
    let mut clients: Vec<(TcpStream, usize)> = (0..CLIENTS)
        .map(|_| {
            let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
            socket.set_recv_buffer_size(4096).unwrap();
            socket.connect(&server.address.into()).unwrap();
            socket.set_nonblocking(true).unwrap();
            (socket.into(), 0)
        })
        .collect();
    let (mut before, mut unchanged) = (Vec::new(), 0);
    let until = Instant::now() + 3 * patience();
    while unchanged < 5 {
        assert!(Instant::now() < until, "not all of them wait: {before:?}");
        for (stream, sent) in &mut clients {
            while let Ok(n @ 1..) = stream.write(&requests[*sent..]) {
                *sent += n;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        let queues = queues(server);
        let unread = queues.iter().filter(|queue| !queue.ends_with(":00000000"));
        let all_wait = unread.count() >= CLIENTS && queues == before;
        unchanged = if all_wait { unchanged + 1 } else { 0 };
        before = queues;
    }
    clients.into_iter().map(|(stream, _)| stream).collect()
}

/// A question for the head alone is answered without a place for long answers, and one that
/// finds none is told so. Neither is an export, though both begin as one. 28 posts of 4 KB
/// nearly fill what each export may have, so for all of these clients it would be 8 MB.
///
/// A client of HTTP/1.0 is told 426, and its export goes before that too. That is not tried
/// here, since the writer waits there only if other answers have just filled the connection.
/// By hand, on 28 December 2026, sixty of those cost 0.2 MB, and 7.6 MB without the drop.
#[test]
fn nothing_is_set_aside_for_an_answer_that_is_no_export() {
    let repo = large_posts(84, 4000);
    let limits = Limits {
        max_connections: 2 * CLIENTS + 8,
        max_streams: 0,
        // The first of them must not be let go before the last has come to wait.
        write: 4 * patience(),
        ..Limits::default()
    };
    let server = start("no-export", &repo, limits);
    let paths: Vec<&String> = repo.records.keys().collect();
    // The first such request costs memory of its own, and under an emulator, which counts as
    // this program's, some 5 MB. So one goes before anything is measured.
    let (first, paths) = paths.split_at(28);
    server.deletes_at_once(first.iter().copied());
    for (method, paths) in ["HEAD", "GET"].into_iter().zip(paths.chunks(28)) {
        let request = format!(
            "{method} /xrpc/com.atproto.sync.getRepo?did={DID} HTTP/1.1\r\nHost: {HOST}\r\n\r\n"
        );
        let clients = who_take_nothing(&server, &request);
        let before = memory();
        server.deletes_at_once(paths.iter().copied());
        let after = memory();
        println!("{method}: {before} KiB before, {after} KiB after");
        assert!(after < before + 4096, "{method}: {before}, then {after}");
        drop(clients);
    }
}
