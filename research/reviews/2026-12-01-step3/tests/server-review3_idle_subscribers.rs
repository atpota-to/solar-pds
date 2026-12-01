//! Review of step 3: clients that say nothing hold the firehose's places for
//! ever.
//!
//! A subscriber is refused when `max_subscribers` are connected (8 by
//! default). Nothing ever takes a place back: the reader waits on the
//! socket with no timeout, the sender waits on the condition variable with
//! no timeout and writes nothing while there is nothing new, so a client
//! that completes the handshake and then sends and reads nothing keeps its
//! place until it chooses to leave. Eight such clients, from anyone on the
//! internet, and the relay is refused with 503 for as long as they stay:
//! nothing the account writes reaches the network.
//!
//! The test gives the idle clients every place, then lets a relay try once a
//! second for 65 seconds (longer than any idle limit the server has, so a
//! fix by timeout passes too). It is refused every time.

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
use std::time::{Duration, Instant};

const DID: &str = "did:plc:iiiiiiiiiiiiiiiiiiiiiiii";

fn start(dir: &TempDir, limits: Limits) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x47; 32]).unwrap();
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

/// Opens a subscription and returns the status line's code and the stream.
fn handshake(address: SocketAddr, query: &str) -> (u16, TcpStream) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos{query} HTTP/1.1\r\nHost: a\r\n\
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

#[test]
fn silent_clients_do_not_keep_the_relay_out_for_ever() {
    let dir = TempDir::new("review3-idle-subscribers");
    let limits = Limits {
        max_subscribers: 2,
        ..Limits::default()
    };
    let address = start(&dir, limits);
    // Two clients take every place and then say nothing at all.
    let idle: Vec<TcpStream> = (0..2)
        .map(|_| {
            let (status, stream) = handshake(address, "");
            assert_eq!(status, 101);
            stream
        })
        .collect();

    let began = Instant::now();
    let mut tries = 0;
    let admitted = loop {
        tries += 1;
        let (status, _relay) = handshake(address, "?cursor=0");
        if status == 101 {
            break true;
        }
        assert_eq!(status, 503);
        if began.elapsed() > Duration::from_secs(65) {
            break false;
        }
        std::thread::sleep(Duration::from_secs(1));
    };
    assert!(
        admitted,
        "the relay was refused {tries} times over {:?} while two clients that had said \
         nothing since their handshake held every place",
        began.elapsed()
    );
    drop(idle);
}
