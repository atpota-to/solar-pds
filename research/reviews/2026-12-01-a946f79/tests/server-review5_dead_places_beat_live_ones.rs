//! Review of a946f79: an address's dead subscriptions count against it
//! ahead of its live one.
//!
//! A subscription whose client vanished without a FIN (a NAT or router that
//! lost its state, an address change, a network cut) looks to the server
//! like a client that has said nothing: the reader waits with no timeout and
//! the sender only notices when a write fails. A relay that reconnects then
//! holds two places, a dead one and a live one. Two things go wrong:
//!
//! 1. `SubscriberPlace::take` refuses a newcomer whose address already holds
//!    `subscribers_per_address` places before it looks at how quiet they
//!    are. A relay whose two earlier subscriptions died is refused ("Too many
//!    firehose subscribers from one address") with places free, for as long
//!    as the dead ones last, however long past `Limits::quiet` they are.
//!
//! 2. When every place is taken, the fair-share rule takes the *newest* place
//!    of the crowded address. After a reconnect that is the live one: the
//!    relay that just pinged is cut off and the dead subscription stays.
//!
//! Silent clients stand in for dead ones here; the server cannot tell them
//! apart, which is the point of `Limits::quiet`.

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

const DID: &str = "did:plc:ssssssssssssssssssssssss";

fn start(dir: &TempDir, limits: Limits) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x53; 32]).unwrap();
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

/// Opens a subscription as the proxy would pass it on for a client at
/// `from`; returns the status line (and body, if refused) and the stream.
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
    let status = head.lines().next().unwrap_or("").to_owned();
    if status.starts_with("HTTP/1.1 101") {
        return (status, stream);
    }
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let mut body = Vec::new();
    let _ = stream.read_to_end(&mut body);
    (
        format!("{status} {}", String::from_utf8_lossy(&body)),
        stream,
    )
}

/// Whether the subscription still answers a ping.
fn answers(stream: &mut TcpStream) -> bool {
    // A masked ping with a two-byte payload.
    if stream
        .write_all(&[0x89, 0x82, 1, 2, 3, 4, b'h' ^ 1, b'i' ^ 2])
        .is_err()
    {
        return false;
    }
    let mut first = [0u8; 2];
    stream.read_exact(&mut first).is_ok() && first[0] == 0x8a
        && {
            let mut rest = vec![0u8; usize::from(first[1] & 0x7f)];
            stream.read_exact(&mut rest).is_ok()
        }
}

#[test]
fn a_relay_whose_old_subscriptions_died_gets_back_in() {
    let dir = TempDir::new("review5-dead-places-refuse");
    let limits = Limits {
        quiet: Duration::from_secs(1),
        ..Limits::default()
    };
    let address = start(&dir, limits);
    let relay = "203.0.113.9";
    // Two subscriptions that died without a word.
    let (status, _dead1) = handshake(address, relay);
    assert!(status.starts_with("HTTP/1.1 101"), "{status}");
    let (status, _dead2) = handshake(address, relay);
    assert!(status.starts_with("HTTP/1.1 101"), "{status}");
    // Well past the quiet limit, the relay reconnects. Fourteen places are
    // free, and both of its old ones are quiet.
    std::thread::sleep(Duration::from_millis(1500));
    let (status, _live) = handshake(address, relay);
    assert!(
        status.starts_with("HTTP/1.1 101"),
        "the relay was refused while its only places were two that had been quiet for \
         longer than the quiet limit, and {} were free: {status}",
        limits.max_subscribers - 2
    );
}

#[test]
fn the_crowded_address_gives_up_its_dead_place_not_its_live_one() {
    let dir = TempDir::new("review5-dead-places-crowded");
    let limits = Limits {
        max_subscribers: 3,
        ..Limits::default()
    };
    let address = start(&dir, limits);
    let relay = "203.0.113.9";
    // The relay's first subscription, which then died without a word.
    let (status, _dead) = handshake(address, relay);
    assert!(status.starts_with("HTTP/1.1 101"), "{status}");
    let (status, _other) = handshake(address, "198.51.100.1");
    assert!(status.starts_with("HTTP/1.1 101"), "{status}");
    // The relay reconnects, and pings as a relay does.
    let (status, mut live) = handshake(address, relay);
    assert!(status.starts_with("HTTP/1.1 101"), "{status}");
    assert!(answers(&mut live));
    // Every place is taken. A newcomer from a third address.
    let (status, _newcomer) = handshake(address, "192.0.2.4");
    assert!(status.starts_with("HTTP/1.1 101"), "{status}");
    assert!(
        answers(&mut live),
        "the relay's live subscription, which had just pinged, was the one ended; its \
         silent one keeps its place"
    );
}
