//! Floods of connections that end, against newcomers slow to send their
//! request, as a phone on a poor network is. On a fast machine the server
//! reads a newcomer's request before the next connection of a flood comes;
//! on a slow one, such as a Pi under load, it may not, and a newcomer still
//! waiting to be read is what a later connection displaces if nothing has
//! waited longer. These newcomers wait 50 ms before sending, which brings
//! the same race to any machine.
//!
//! The first flood sends whole requests that end their connections and
//! never closes: such a connection has nothing more to send, and gives way
//! as an idle one does. The second sends bodies the server refuses unread
//! and goes on sending: such a connection keeps its place for a while, so
//! that a client can read its refusal, but only a quarter of the places are
//! kept so.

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

/// A request whose body the server refuses without reading it: far more
/// than a sign-in may send.
const REFUSED: &[u8] =
    b"POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: pds.test\r\n\
    Content-Type: application/json\r\nContent-Length: 100000000\r\n\r\n{\"identifier\":\"";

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

/// Reads an answer's status, if one comes within `wait`.
fn status(stream: &mut TcpStream, wait: Duration) -> Option<u16> {
    stream.set_read_timeout(Some(wait)).unwrap();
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

/// A newcomer that takes 50 ms to send its request: the status of its
/// answer, if one came within a second.
fn slow_newcomer(address: SocketAddr) -> Option<u16> {
    let mut stream = TcpStream::connect(address).ok()?;
    std::thread::sleep(Duration::from_millis(50));
    write!(stream, "GET /xrpc/_health HTTP/1.1\r\nHost: {HOST}\r\n\r\n").ok()?;
    status(&mut stream, Duration::from_secs(1))
}

/// A hundred connections a second for 7 s, each sending `request` and left
/// open; with `trickle`, each of the last 300 is sent a few bytes more
/// every 10 ms. Newcomers ask ten times a second from 2.5 s on: how many
/// were answered and how many not.
fn flood(name: &str, request: &'static [u8], trickle: bool) -> (usize, usize) {
    let (address, _dir) = start(name);
    let attacker = std::thread::spawn(move || {
        let mut held: Vec<TcpStream> = Vec::new();
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(7) {
            if let Ok(mut s) = TcpStream::connect(address) {
                let _ = s.write_all(request);
                let _ = s.set_nonblocking(true);
                held.push(s);
            }
            if trickle {
                let from = held.len().saturating_sub(300);
                for s in &mut held[from..] {
                    let _ = s.write(b"aaaaaaaaaaaaaaaa");
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        held.len()
    });
    std::thread::sleep(Duration::from_millis(2500));
    let (mut answered, mut not) = (0, 0);
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(4) {
        match slow_newcomer(address) {
            Some(200) => answered += 1,
            _ => not += 1,
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let opened = attacker.join().unwrap();
    eprintln!(
        "{name}: {opened} connections over 7 s; of the slow newcomers, {answered} answered and \
         {not} not"
    );
    (answered, not)
}

#[test]
fn the_refused_request_is_refused_unread() {
    let (address, _dir) = start("closing-floods-refused");
    let mut stream = TcpStream::connect(address).unwrap();
    stream.write_all(REFUSED).unwrap();
    // Refused for its length, before any of the body is read.
    assert_eq!(status(&mut stream, Duration::from_secs(5)), Some(400));
}

#[test]
fn requests_that_end_their_connections_keep_no_slow_newcomer_out() {
    let (answered, not) = flood(
        "closing-floods-ended",
        b"GET /xrpc/_health HTTP/1.0\r\nHost: pds.test\r\n\r\n",
        false,
    );
    assert!(not * 4 <= answered, "{not} of {}", answered + not);
}

#[test]
fn refused_bodies_still_coming_keep_no_slow_newcomer_out() {
    let (answered, not) = flood("closing-floods-trickle", REFUSED, true);
    assert!(not * 4 <= answered, "{not} of {}", answered + not);
}
