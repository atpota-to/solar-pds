//! Review of 31de3cc: three well-behaved subscribers behind one address
//! throw one another out without end.
//!
//! A newcomer from an address that already holds `subscribers_per_address`
//! (2) places takes the place of that address's subscriber heard from least
//! recently (crates/server/src/serve.rs, `SubscriberPlace::take`), on the
//! guess that it is the same client coming back after its connection died.
//! Behind one address there are often several clients: a self-hoster's
//! relay, Jetstream and AppView on one box, or anything behind one NAT.
//! Each live subscriber that loses its place reconnects (a relay redials at
//! once after a connection that had been up), takes the place of another
//! live one, and so on. Before this commit the third was refused, and
//! things settled.
//!
//! Each client here pings every 100 ms and reconnects as soon as its
//! subscription ends, or half a second after it is refused.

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

const DID: &str = "did:plc:cccccccccccccccccccccccc";

fn start(dir: &TempDir, limits: Limits) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x62; 32]).unwrap();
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
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            break;
        }
        got.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&got).into_owned();
    (head.lines().next().unwrap_or("").to_owned(), stream)
}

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

#[test]
fn three_clients_behind_one_address_settle() {
    let dir = TempDir::new("rev6-shared-address-churn");
    let address = start(&dir, Limits::default());
    let from = "198.51.100.20";
    let until = Instant::now() + Duration::from_secs(3);
    let clients: Vec<_> = (0..3)
        .map(|n| {
            std::thread::spawn(move || {
                // Staggered, so that the first two are settled when the
                // third comes.
                std::thread::sleep(Duration::from_millis(200 * n));
                let mut lost = 0u32;
                let mut refused = 0u32;
                while Instant::now() < until {
                    let (status, mut stream) = handshake(address, from);
                    if !status.starts_with("HTTP/1.1 101") {
                        refused += 1;
                        std::thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                    loop {
                        if Instant::now() >= until {
                            return (lost, refused);
                        }
                        if !answers(&mut stream) {
                            lost += 1;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                (lost, refused)
            })
        })
        .collect();
    let results: Vec<(u32, u32)> = clients.into_iter().map(|c| c.join().unwrap()).collect();
    let lost: u32 = results.iter().map(|r| r.0).sum();
    assert!(
        lost <= 1,
        "in 3 s, live subscriptions that were pinging every 100 ms lost their places {lost} \
         times (lost, refused per client: {results:?}); three clients behind one address \
         never settle"
    );
}
