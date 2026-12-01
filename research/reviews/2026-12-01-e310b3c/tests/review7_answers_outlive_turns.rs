//! `Limits::max_proxied` is documented as bounding the answers held in
//! memory ("Each holds its answer whole, up to 2 MiB, until it is sent
//! back", and docs/server.md: "at most about 16 MiB of memory goes to
//! answers in transit"). But the turn is given back when `run_proxy`
//! returns, before the answer is written to the client, and writing it to a
//! client that reads slowly takes up to `Limits::write` (30 s) for each 64
//! KiB: about 16 minutes for 2 MiB. Meanwhile other requests take turns and
//! hold answers of their own. A proxied answer also takes no place for
//! long answers (`max_streams`), unlike a blob over 64 KiB, so such
//! connections cannot be displaced either.
//!
//! Here, with one turn, a dozen clients that do not read each get their
//! answer fetched and held at once.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod review7_support;

use review7_support::*;
use socket2::{Domain, Socket, Type};
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Each answer: just under 2 MiB, the most the server takes.
const ANSWER: usize = 1900 * 1024;

/// A stand-in AppView that answers every request with the same large body,
/// written from one buffer, so that what it holds does not grow with the
/// number of requests.
fn big_appview() -> (SocketAddr, Arc<AtomicUsize>) {
    static ONE: OnceLock<Vec<u8>> = OnceLock::new();
    let whole = ONE.get_or_init(|| {
        let mut out = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            ANSWER
        )
        .into_bytes();
        out.push(b'"');
        out.resize(out.len() + ANSWER - 2, b'x');
        out.push(b'"');
        out
    });
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let counted = counted.clone();
            std::thread::spawn(move || {
                let mut got = Vec::new();
                let mut piece = [0u8; 4096];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut piece) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(&piece[..n]),
                    }
                }
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = stream.write_all(whole);
            });
        }
    });
    (address, asked)
}

/// A client that reads slowly: a tiny receive buffer, and it never reads.
fn slow_client(server: &Server) -> TcpStream {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    socket.connect(&server.address.into()).unwrap();
    socket.into()
}

fn rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap()
}

#[test]
fn one_turn_holds_one_answer_at_a_time() {
    let (appview, asked) = big_appview();
    let limits = Limits {
        max_proxied: 1,
        proxy_wait: Duration::from_millis(500),
        ..Limits::default()
    };
    let server = start(
        "review7-outlive",
        limits,
        &[(APPVIEW, format!("http://{appview}"))],
    );
    let access = sign_in(&server, &server.password);
    // Warm up: one answer fetched and read, so that the allocator has seen
    // an answer of this size before the measurement starts.
    let reply = call(
        &server,
        "GET",
        "app.bsky.actor.getProfile?actor=warm.test",
        &format!("Authorization: Bearer {access}\r\n"),
        "",
    );
    assert_eq!(reply.status, 200);
    std::thread::sleep(Duration::from_millis(300));
    let before = rss_kib();
    let before_asked = asked.load(Ordering::SeqCst);

    let clients: Vec<TcpStream> = (0..12)
        .map(|i| {
            let mut stream = slow_client(&server);
            write!(
                stream,
                "GET /xrpc/app.bsky.actor.getProfile?actor=c{i}.test HTTP/1.1\r\nHost: {HOST}\r\n\
                 Authorization: Bearer {access}\r\n\r\n"
            )
            .unwrap();
            // One after another, each given time to be fetched.
            std::thread::sleep(Duration::from_millis(250));
            stream
        })
        .collect();
    std::thread::sleep(Duration::from_secs(2));
    let fetched = asked.load(Ordering::SeqCst) - before_asked;
    let after = rss_kib();
    eprintln!(
        "max_proxied 1: {fetched} answers of {} KiB fetched for 12 clients that do not read; \
         resident {before} KiB -> {after} KiB (+{} KiB)",
        ANSWER / 1024,
        after.saturating_sub(before)
    );
    // With one turn, only one answer may be held: the rest wait for the
    // turn, which the first holds until its client has its answer, and are
    // told 503 after half a second.
    assert!(
        fetched <= 1,
        "{fetched} answers were held at once with max_proxied = 1 (resident +{} KiB)",
        after.saturating_sub(before)
    );
    drop(clients);
}

/// A measurement, not a check: with the default limits (eight turns, 64
/// connections), how much is held when 60 clients that do not read ask at
/// once. `cargo test -p solarpds-server --test review7_answers_outlive_turns
/// -- --ignored --nocapture`.
#[test]
#[ignore]
fn measure_with_default_limits() {
    let (appview, asked) = big_appview();
    let server = start(
        "review7-outlive-default",
        Limits::default(),
        &[(APPVIEW, format!("http://{appview}"))],
    );
    let access = sign_in(&server, &server.password);
    let reply = call(
        &server,
        "GET",
        "app.bsky.actor.getProfile?actor=warm.test",
        &format!("Authorization: Bearer {access}\r\n"),
        "",
    );
    assert_eq!(reply.status, 200);
    std::thread::sleep(Duration::from_millis(300));
    let before = rss_kib();
    let before_asked = asked.load(Ordering::SeqCst);
    let clients: Vec<TcpStream> = (0..60)
        .map(|i| {
            let mut stream = slow_client(&server);
            write!(
                stream,
                "GET /xrpc/app.bsky.actor.getProfile?actor=c{i}.test HTTP/1.1\r\nHost: {HOST}\r\n\
                 Authorization: Bearer {access}\r\n\r\n"
            )
            .unwrap();
            stream
        })
        .collect();
    std::thread::sleep(Duration::from_secs(8));
    let fetched = asked.load(Ordering::SeqCst) - before_asked;
    let after = rss_kib();
    // And is the server still there for anyone else?
    let probe = TcpStream::connect(server.address).map(|mut s| {
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = write!(s, "GET /xrpc/_health HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
        let mut got = [0u8; 64];
        let n = s.read(&mut got).unwrap_or(0);
        String::from_utf8_lossy(&got[..n.min(12)]).into_owned()
    });
    eprintln!(
        "default limits: {fetched} answers of {} KiB held for 60 clients that do not read; \
         resident {before} KiB -> {after} KiB (+{} KiB); a newcomer is answered {probe:?}",
        ANSWER / 1024,
        after.saturating_sub(before)
    );
    drop(clients);
}
