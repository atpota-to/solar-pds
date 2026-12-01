//! d404ee1 has a closing connection (`Place::closing` in
//! crates/server/src/serve.rs) say it began waiting two seconds in the
//! future, so that the connections that began waiting before then give
//! way first. A connection that has just been accepted and whose request
//! has not yet arrived is one of those: it is marked waiting from the
//! moment it is admitted. So for two seconds after a connection begins to
//! close, every newcomer gives way before it, and the next connection to
//! arrive takes a newcomer's place, not the closing one's.
//!
//! A client that wants to keep others out needs no more than that: it
//! fills the places with connections that each ask for one small thing
//! with `Connection: close` and then stay open, which the server waits two
//! seconds on, and it opens another every few tens of milliseconds. Each
//! newcomer whose request takes longer than that to arrive, which is any
//! client a network away, has its connection shut before it is read. At
//! b47de1f the closing connections gave way first, being the oldest, and
//! a newcomer kept its place until 64 more connections had arrived.
//!
//! Here the default limits (64 places), loopback, and a newcomer whose
//! request arrives 150 ms after it connects, as over a long path.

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

const DID: &str = "did:plc:cccccccccccccccccccccccc";
const HOST: &str = "pds.test";
const ASK: &str = "GET /xrpc/com.atproto.server.describeServer HTTP/1.1\r\nHost: pds.test\r\n";

fn start(name: &str) -> (SocketAddr, TempDir) {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x95; 32]).unwrap();
    store
        .create_account(DID, &key, 1_800_000_000_000_000)
        .unwrap();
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

/// A connection that asks for something small with `Connection: close`,
/// reads the answer to its end, and then stays open: the server waits two
/// seconds for it to go.
fn closing(address: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(stream, "{ASK}Connection: close\r\n\r\n").unwrap();
    let mut got = Vec::new();
    let _ = stream.read_to_end(&mut got);
    assert!(
        got.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&got)
    );
    stream
}

/// A newcomer whose request arrives 150 ms after it connects; `crowd` more
/// closing connections arrive meanwhile. Returns the newcomer's first line
/// of answer, or what happened instead.
fn newcomer(address: SocketAddr, crowd: usize) -> String {
    // Every place but none spare: 64 connections closing.
    let held: Vec<TcpStream> = (0..64).map(|_| closing(address)).collect();
    let mut slow = TcpStream::connect(address).unwrap();
    slow.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let more: Vec<TcpStream> = (0..crowd).map(|_| closing(address)).collect();
    std::thread::sleep(Duration::from_millis(120));
    let sent = write!(slow, "{ASK}\r\n");
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    let ended = loop {
        match slow.read(&mut buf) {
            Ok(0) => break "closed".to_owned(),
            Ok(n) => {
                got.extend_from_slice(&buf[..n]);
                if got.windows(4).any(|w| w == b"\r\n\r\n") {
                    break "answered".to_owned();
                }
            }
            Err(e) => break format!("read failed: {e}"),
        }
    };
    drop((held, more));
    let first = String::from_utf8_lossy(&got)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned();
    format!("{first} ({ended}; write {sent:?})")
}

#[test]
fn closing_connections_outrank_a_newcomer() {
    let (address, _dir) = start("review11-closing-outranks");
    let got = newcomer(address, 1);
    eprintln!("the newcomer: {got}");
    assert!(
        got.starts_with("HTTP/1.1 200"),
        "with every place held by a connection closing, one more such connection, \
         arriving 30 ms after a newcomer, took the newcomer's place and not a closing \
         one's: {got}"
    );
}

#[test]
fn with_no_one_after_it_the_newcomer_is_answered() {
    // The control: nobody arrives after the newcomer.
    let (address, _dir) = start("review11-closing-outranks-control");
    let got = newcomer(address, 0);
    assert!(got.starts_with("HTTP/1.1 200"), "{got}");
}
