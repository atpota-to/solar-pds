//! Review of a946f79: one IPv6 site still holds every firehose place, so a
//! relay is kept out as before.
//!
//! `client_key` (crates/server/src/serve.rs) counts an IPv6 client by its
//! /64. A home connection is commonly delegated a /56 (256 /64s), and a
//! free tunnel a /48 (65,536). Each /64 is then a different "address":
//! `subscribers_per_address` never applies, and the fair-share rule in
//! `SubscriberPlace::take` only takes a place from an address holding at
//! least two more than the newcomer's, which none does. Clients that ping
//! more often than `Limits::quiet` are never quiet. So sixteen clients, one
//! from each of sixteen /64s of one /56, keep every relay out for as long as
//! they like, which is what review4_pinging_subscribers says a fix must stop.
//!
//! Default limits, with the quiet limit cut to 2 s. The relay tries every
//! 500 ms for 10 s.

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

const DID: &str = "did:plc:qqqqqqqqqqqqqqqqqqqqqqqq";

fn start(dir: &TempDir, limits: Limits) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x51; 32]).unwrap();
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

/// Opens a subscription as the proxy in front would pass it on for a
/// client at `from`, and returns the status code and the stream.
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
fn one_ipv6_site_cannot_keep_the_relay_out() {
    let dir = TempDir::new("review5-one-site-many-prefixes");
    let limits = Limits {
        quiet: Duration::from_secs(2),
        ..Limits::default()
    };
    let address = start(&dir, limits);
    // One client from each of the first sixteen /64s of 2001:db8:0::/56,
    // all pinging more often than the quiet limit.
    let stop = Arc::new(AtomicBool::new(false));
    let mut pingers = Vec::new();
    for n in 0..limits.max_subscribers {
        let from = format!("2001:db8:0:{n:x}::1");
        let (status, mut stream) = handshake(address, "", &from);
        // Changed from the reviewer's, which expected all sixteen in: with a
        // limit for each /48, those past it are refused while the others
        // are in use. What matters is that the relay gets in, below.
        if status == 503 {
            continue;
        }
        assert_eq!(status, 101, "{from}");
        let stop = stop.clone();
        pingers.push(std::thread::spawn(move || {
            let mut reader = stream.try_clone().unwrap();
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
    let still: usize = pingers
        .into_iter()
        .map(|p| usize::from(p.join().unwrap()))
        .sum();
    assert!(
        admitted,
        "the relay was refused {tries} times over {:?}, five times the quiet limit, while \
         sixteen pinging clients from one /56 held every place ({still} still connected)",
        began.elapsed()
    );
}
