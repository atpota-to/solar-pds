//! ddbe1e7 answers "anyone could shut everyone out with slow sign-in
//! bodies" by leaving the place of a body anyone may send free for a
//! newcomer until it has all come. A cheaper way to the same end is left:
//! any request whose answer ends the connection, as every HTTP/1.0 request,
//! every `Connection: close` and every refused body does, is followed by
//! `close_gently` (crates/server/src/serve.rs), which waits up to
//! `PATIENCE`, 2 s, for the client to close, with the place still marked
//! busy, so not given to a newcomer. A client that sends such a request
//! and never closes holds a place for 2 s; with the default 64 places,
//! about 32 new connections a second, each a 50-byte request with no token,
//! keep every place taken, and newcomers are told 503.
//!
//! Whether this reaches the server depends on the proxy in front: a proxy
//! that keeps its own connections to the server and closes them itself
//! absorbs it. Without one, or with one that passes connections through
//! (a TCP proxy, a tunnel), it does.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

const HOST: &str = "pds.test";

fn start(name: &str) -> (SocketAddr, TempDir) {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    let app = App::new(
        store,
        Config {
            hostname: HOST.into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        panic!(
            "the listener stopped: {}",
            serve(listener, app, Limits::default())
        )
    });
    (address, dir)
}

/// What a newcomer is told: the status of its answer, if one came within
/// a second.
fn newcomer(address: SocketAddr) -> Option<u16> {
    let mut stream = TcpStream::connect(address).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let _ = write!(stream, "GET /xrpc/_health HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
    let mut got = Vec::new();
    let mut piece = [0u8; 1024];
    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => break,
            Ok(n) => got.extend_from_slice(&piece[..n]),
        }
    }
    String::from_utf8_lossy(got.get(9..12)?).parse().ok()
}

/// Opens a hundred connections a second for 7 s, each sending `request`
/// and then left open and unread, and asks as a newcomer ten times a
/// second from 2.5 s on: how many newcomers were answered and how many
/// turned away.
fn flood(name: &str, request: &'static [u8]) -> (usize, usize) {
    let (address, _dir) = start(name);
    let attacker = std::thread::spawn(move || {
        let mut held = Vec::new();
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(7) {
            if let Ok(mut s) = TcpStream::connect(address) {
                let _ = s.write_all(request);
                held.push(s);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        held.len()
    });
    // Time for the places to fill.
    std::thread::sleep(Duration::from_millis(2500));
    let mut answered = 0;
    let mut refused = 0;
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(4) {
        match newcomer(address) {
            Some(200) => answered += 1,
            _ => refused += 1,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let opened = attacker.join().unwrap();
    eprintln!(
        "{name}: {opened} connections over 7 s; of the newcomers, {answered} answered and \
         {refused} turned away"
    );
    (answered, refused)
}

#[test]
fn a_hundred_requests_a_second_that_end_their_connections_keep_everyone_out() {
    // Each an HTTP/1.0 request, answered at once: its place is then held,
    // busy, for 2 s.
    let (answered, refused) = flood(
        "review9-closing-holds",
        b"GET /xrpc/_health HTTP/1.0\r\nHost: pds.test\r\n\r\n",
    );
    assert!(
        refused * 4 <= answered,
        "a hundred 50-byte requests a second, with no token, turned away {refused} of \
         {} newcomers",
        answered + refused
    );
}

#[test]
fn the_same_flood_kept_alive_keeps_no_one_out() {
    // A control: the same requests in HTTP/1.1, whose connections then wait
    // for their next request, a place a newcomer may take.
    let (answered, refused) = flood(
        "review9-closing-control",
        b"GET /xrpc/_health HTTP/1.1\r\nHost: pds.test\r\n\r\n",
    );
    assert!(
        refused * 4 <= answered,
        "{refused} of {}",
        answered + refused
    );
}
