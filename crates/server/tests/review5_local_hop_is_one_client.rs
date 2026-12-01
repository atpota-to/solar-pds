//! Review of a946f79: behind two proxies, every firehose client is one
//! "address", and the firehose takes two subscribers in all.
//!
//! `subscribe` (crates/server/src/respond.rs) keeps the last entry of the
//! last `X-Forwarded-For` header, and `client_key` (serve.rs) believes it
//! whenever the peer is local, even when that entry is itself a local
//! address. It is one whenever the proxy in front of the server is itself
//! behind another hop on the same machine or network: Caddy behind
//! `cloudflared`, Caddy in Docker reached through `docker-proxy`, nginx
//! behind a local TLS terminator. The proxy next to the server then appends
//! the hop's address (127.0.0.1, 172.17.0.1, 10.x), and every client gets
//! that key. With `subscribers_per_address` at 2, the third subscriber of
//! any kind is refused, and two clients that ping keep every relay out:
//! the fair-share rule never applies, since the newcomer's own key already
//! holds two.
//!
//! The same values with the hop's entry skipped (the rightmost entry that
//! is not local) tell the three clients apart.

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

const DID: &str = "did:plc:rrrrrrrrrrrrrrrrrrrrrrrr";

fn start(dir: &TempDir, limits: Limits) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap();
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

/// Opens a subscription with this `X-Forwarded-For` value, and returns the
/// status line and body and the stream.
fn handshake(address: SocketAddr, forwarded: &str) -> (String, TcpStream) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: a\r\n\
         X-Forwarded-For: {forwarded}\r\n\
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
    if head.starts_with("HTTP/1.1 101") {
        return (head.lines().next().unwrap_or("").to_owned(), stream);
    }
    // A refusal: its body says why.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let mut body = Vec::new();
    let _ = stream.read_to_end(&mut body);
    (
        format!(
            "{} {}",
            head.lines().next().unwrap_or(""),
            String::from_utf8_lossy(&body)
        ),
        stream,
    )
}

#[test]
fn clients_behind_a_second_local_hop_are_told_apart() {
    let dir = TempDir::new("review5-local-hop");
    let limits = Limits::default();
    let address = start(&dir, limits);
    let mut held = Vec::new();
    // Three different clients, as Caddy reports them when it is itself
    // reached through cloudflared on the same machine.
    for client in ["198.51.100.1", "203.0.113.2", "192.0.2.3"] {
        let (status, stream) = handshake(address, &format!("{client}, 127.0.0.1"));
        assert!(
            status.starts_with("HTTP/1.1 101"),
            "client {client} refused after {} others, with {} places free: {status}",
            held.len(),
            limits.max_subscribers - held.len()
        );
        held.push(stream);
    }
}
