//! Review of step 3: cursors the lexicon allows are refused before the
//! upgrade.
//!
//! `cursor` in `com.atproto.sync.subscribeRepos` is an `integer` with no
//! minimum. The reference PDS (`@atproto/pds`, api/com/atproto/sync/
//! subscribeRepos.js) takes a negative one as a cursor before every event
//! and replays from the oldest kept. Here a `-` sign is answered with HTTP
//! 400 and no WebSocket at all, which a consumer reports as a failed
//! connection, not as an error frame it knows how to handle.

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

fn start(dir: &TempDir) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x48; 32]).unwrap();
    store
        .create_account(
            "did:plc:qqqqqqqqqqqqqqqqqqqqqqqq",
            &key,
            1_800_000_000_000_000,
        )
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
    std::thread::spawn(move || {
        panic!(
            "the listener stopped: {}",
            serve(listener, app, Limits::default())
        )
    });
    address
}

fn status(address: SocketAddr, cursor: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos?cursor={cursor} HTTP/1.1\r\nHost: a\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    let mut reply = [0u8; 12];
    stream.read_exact(&mut reply).unwrap();
    String::from_utf8_lossy(&reply[9..12]).into_owned()
}

#[test]
fn every_integer_cursor_gets_a_websocket() {
    let dir = TempDir::new("review3-negative-cursor");
    let address = start(&dir);
    let answers: Vec<(&str, String)> = ["0", "-1", "-9007199254740991"]
        .into_iter()
        .map(|c| (c, status(address, c)))
        .collect();
    assert!(
        answers.iter().all(|(_, s)| s == "101"),
        "integer cursors refused before the upgrade: {answers:?}"
    );
}
