//! Review of 31de3cc: a stranger in the relay's /24 (or /48) ends the
//! relay's live subscription whenever it likes, with most places free.
//!
//! `SubscriberPlace::take` (crates/server/src/serve.rs) checks the group
//! limit before it looks at whether the server is full. A newcomer whose
//! /24 or /48 already holds `subscribers_per_group` (4) places takes the
//! place of the group's subscriber heard from least recently, whoever that
//! is. Unlike the per-address rule, nothing says that subscriber is the
//! newcomer's own earlier connection: the group is a whole /24 or /48,
//! which on a cloud host is shared by unrelated customers (one region's
//! IPv6 /48, one IPv4 /24 of VMs). So anyone who can rent two machines in
//! the relay's block holds three places, pings them, opens a fourth, and
//! the relay, which pings only every 30 s, is the one heard from least
//! recently. It can repeat that every time the relay reconnects.
//!
//! The relay is not quiet (it has just pinged), the server is far from
//! full (5 of 16 places), and no group holds more than its share.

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

const DID: &str = "did:plc:gggggggggggggggggggggggg";

fn start(dir: &TempDir, limits: Limits) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap();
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

/// Opens a subscription as a local proxy passes it on for a client at
/// `from`; returns the status line and the stream.
fn handshake(address: SocketAddr, from: &str) -> (String, TcpStream) {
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
        if stream.read(&mut byte).unwrap() == 0 {
            break;
        }
        got.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&got).into_owned();
    (head.lines().next().unwrap_or("").to_owned(), stream)
}

/// Whether the subscription still answers a ping.
fn answers(stream: &mut TcpStream) -> bool {
    if stream
        .write_all(&[0x89, 0x82, 1, 2, 3, 4, b'h' ^ 1, b'i' ^ 2])
        .is_err()
    {
        return false;
    }
    let mut first = [0u8; 2];
    stream.read_exact(&mut first).is_ok() && first[0] == 0x8a && {
        let mut rest = vec![0u8; usize::from(first[1] & 0x7f)];
        stream.read_exact(&mut rest).is_ok()
    }
}

fn kicked_by_neighbours(name: &str, relay: &str, others: [&str; 4]) {
    let dir = TempDir::new(name);
    let limits = Limits::default();
    let address = start(&dir, limits);
    let (status, mut relay_stream) = handshake(address, relay);
    assert!(status.starts_with("HTTP/1.1 101"), "{status}");
    // The relay pings, as it does every 30 s.
    assert!(answers(&mut relay_stream));
    // Someone else in the same block: three subscriptions from two of its
    // own addresses, each pinged once the relay has.
    let mut held = Vec::new();
    for from in &others[..3] {
        let (status, stream) = handshake(address, from);
        assert!(status.starts_with("HTTP/1.1 101"), "{from}: {status}");
        held.push(stream);
    }
    for stream in &mut held {
        assert!(answers(stream));
    }
    // One more from that someone. Changed from the reviewer's, which
    // expected it to get in: with a limit for each group of addresses it is
    // refused instead, its group being full of places in use. What matters
    // is the relay's place, below.
    let (status, _fourth) = handshake(address, others[3]);
    assert!(
        status.starts_with("HTTP/1.1 101") || status.starts_with("HTTP/1.1 503"),
        "{status}"
    );
    assert!(
        answers(&mut relay_stream),
        "the relay at {relay}, which had just pinged, lost its place to {}, a different \
         address that merely shares its group, while {} of {} places were free",
        others[3],
        limits.max_subscribers - 4,
        limits.max_subscribers
    );
}

#[test]
fn a_stranger_in_the_relays_slash24_ends_its_live_subscription() {
    kicked_by_neighbours(
        "rev6-group-kick-v4",
        "203.0.113.9",
        [
            "203.0.113.77",
            "203.0.113.77",
            "203.0.113.78",
            "203.0.113.78",
        ],
    );
}

#[test]
fn a_stranger_in_the_relays_slash48_ends_its_live_subscription() {
    // A cloud region hands out /64s from one /48: the relay has one of
    // them, and two machines rented in the same region have two others.
    kicked_by_neighbours(
        "rev6-group-kick-v6",
        "2a01:4f8:c17:1::1",
        [
            "2a01:4f8:c17:2::1",
            "2a01:4f8:c17:2::1",
            "2a01:4f8:c17:3::1",
            "2a01:4f8:c17:3::1",
        ],
    );
}
