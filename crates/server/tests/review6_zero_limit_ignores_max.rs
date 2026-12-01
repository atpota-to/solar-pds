//! Review of 31de3cc: a per-address or per-group limit of 0 turns off
//! `max_subscribers` for every client that has an address.
//!
//! In `SubscriberPlace::take` (crates/server/src/serve.rs) the first two
//! branches are taken when the newcomer's address (or group) holds at least
//! the limit, and then give up "its own least lately heard place". With a
//! limit of 0 the branch is always taken, there is no such place, `gone` is
//! `None`, and the newcomer is let in without the `max_subscribers` check,
//! which only the third branch makes. Each subscriber holds two threads, so
//! the cap is what bounds them. A limit of 0 is a value `Limits` (a public
//! struct with public fields) accepts; the program itself uses the defaults.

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
use std::time::Duration;

const DID: &str = "did:plc:oooooooooooooooooooooooo";

fn start(dir: &TempDir, limits: Limits) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x63; 32]).unwrap();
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

fn status(address: SocketAddr, from: &str) -> (String, TcpStream) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: a\r\n\
         X-Forwarded-For: {from}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    let mut got = Vec::new();
    let mut byte = [0u8; 1];
    while !got.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            break;
        }
        got.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&got).into_owned();
    (head.lines().next().unwrap_or("").to_owned(), stream)
}

fn admitted(limits: Limits, name: &str) -> usize {
    let dir = TempDir::new(name);
    let address = start(&dir, limits);
    let mut held = Vec::new();
    for n in 0..8 {
        let (line, stream) = status(address, &format!("198.51.{n}.7"));
        if line.starts_with("HTTP/1.1 101") {
            held.push(stream);
        }
    }
    held.len()
}

#[test]
fn a_group_limit_of_zero_does_not_lift_the_cap() {
    let limits = Limits {
        max_subscribers: 2,
        subscribers_per_group: 0,
        ..Limits::default()
    };
    let n = admitted(limits, "rev6-zero-group");
    assert!(
        n <= limits.max_subscribers,
        "{n} subscribers admitted with max_subscribers = {}",
        limits.max_subscribers
    );
}

#[test]
fn an_address_limit_of_zero_does_not_lift_the_cap() {
    let limits = Limits {
        max_subscribers: 2,
        subscribers_per_address: 0,
        ..Limits::default()
    };
    let n = admitted(limits, "rev6-zero-address");
    assert!(
        n <= limits.max_subscribers,
        "{n} subscribers admitted with max_subscribers = {}",
        limits.max_subscribers
    );
}
