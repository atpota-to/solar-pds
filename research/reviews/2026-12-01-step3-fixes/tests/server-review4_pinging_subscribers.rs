//! Review of the step 3 fixes: clients that ping now and then still hold
//! every firehose place, so a relay is kept out as before.
//!
//! A subscriber now gives up its place to a newcomer only if its client has
//! said nothing for `Limits::quiet` (60 s by default). Any frame counts, so
//! a client that sends one ping a minute is never quiet. Eight such clients
//! (the default cap) hold every place for as long as they like, and every
//! relay is refused with 503. Any WebSocket client can ping; the reference
//! consumer does so every 10 s and indigo's every 30 s without being asked.
//!
//! The test shortens the quiet limit to 2 s and has two clients, both from
//! one address as the proxy in front reports it (`X-Forwarded-For`), take
//! both places and ping every 500 ms. A relay from another address tries
//! once every 500 ms for 10 s, five times the quiet limit. It is refused
//! every time. A fix that limits places per client address, or that keeps
//! one client from holding every place, passes; so does any fix by which a
//! newcomer from a different address eventually gets in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:pppppppppppppppppppppppp";

fn start(dir: &TempDir, limits: Limits) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x48; 32]).unwrap();
    store
        .create_account(DID, &key, 1_800_000_000_000_000)
        .unwrap();
    let app = App::new(
        store,
        Config {
            hostname: "pds.test".into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    address
}

/// Opens a subscription as a client at `from` and returns the status code
/// and the stream.
fn handshake(address: SocketAddr, query: &str, from: &str) -> (u16, TcpStream) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos{query} HTTP/1.1\r\nHost: a\r\n\
         X-Forwarded-For: {from}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap() == 0 {
            break;
        }
        head.push(byte[0]);
    }
    let status = std::str::from_utf8(&head[9..12]).unwrap().parse().unwrap();
    (status, stream)
}

/// A masked ping with no payload, as a client sends it.
const PING: [u8; 6] = [0x89, 0x80, 1, 2, 3, 4];

#[test]
fn clients_that_ping_do_not_keep_the_relay_out_for_ever() {
    let dir = TempDir::new("review4-pinging-subscribers");
    let limits = Limits {
        max_subscribers: 2,
        quiet: Duration::from_secs(2),
        ..Limits::default()
    };
    let address = start(&dir, limits);
    // Two clients from one address take every place, and ping now and
    // then, more often than the quiet limit.
    let stop = Arc::new(AtomicBool::new(false));
    let mut pingers = Vec::new();
    for _ in 0..2 {
        let (status, mut stream) = handshake(address, "", "203.0.113.9");
        assert_eq!(status, 101);
        let stop = stop.clone();
        pingers.push(std::thread::spawn(move || {
            let mut reader = stream.try_clone().unwrap();
            // Pongs are read and thrown away, so the server never waits.
            std::thread::spawn(move || {
                let mut scrap = [0u8; 256];
                while matches!(reader.read(&mut scrap), Ok(n) if n > 0) {}
            });
            while !stop.load(Ordering::Relaxed) {
                if stream.write_all(&PING).is_err() {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            true
        }));
    }

    let began = Instant::now();
    let mut tries = 0;
    let admitted = loop {
        tries += 1;
        let (status, _relay) = handshake(address, "?cursor=0", "198.51.100.7");
        if status == 101 {
            break true;
        }
        assert_eq!(status, 503);
        if began.elapsed() > Duration::from_secs(10) {
            break false;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    stop.store(true, Ordering::Relaxed);
    let still_connected: Vec<bool> = pingers.into_iter().map(|p| p.join().unwrap()).collect();
    assert!(
        admitted,
        "the relay was refused {tries} times over {:?}, five times the quiet limit, while two \
         clients from one address that pinged every 500 ms held every place (still connected: \
         {still_connected:?})",
        began.elapsed()
    );
}
