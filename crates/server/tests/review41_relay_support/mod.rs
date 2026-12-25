//! For the tests of review 41 that read the firehose of a server they make
//! themselves: a reader, what it hears, and posts written to the store.

#![allow(dead_code, clippy::unwrap_used, clippy::indexing_slicing)]

#[path = "../../../store/tests/common/mod.rs"]
pub mod common;

use solarpds_drisl::Value;
use solarpds_store::{RecordWrite, Store};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DID: &str = "did:plc:ffffffffffffffffffffffff";
pub const DAY: u64 = 24 * 60 * 60 * 1_000_000;

/// The machine's clock, in microseconds since 1970: what the server goes by.
pub fn clock() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

/// Writes a post with this record key and time.
pub fn post(store: &Store, rkey: &str, at: u64) {
    let create = RecordWrite::Create {
        collection: "com.example.note",
        rkey,
        record: b"\xa1e$typepcom.example.note",
    };
    store.write(DID, &[create], at).unwrap();
}

/// A reader of the firehose, with the cursor it comes with if it has one.
pub fn reader(address: SocketAddr, cursor: Option<u64>) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let query = cursor.map(|c| format!("?cursor={c}")).unwrap_or_default();
    let head = format!(
        "GET /xrpc/com.atproto.sync.subscribeRepos{query} HTTP/1.1\r\nHost: a\r\nUpgrade: \
         websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: \
         dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).unwrap();
    let mut got = Vec::new();
    while !got.ends_with(b"\r\n\r\n") {
        got.extend_from_slice(&take::<1>(&mut stream));
    }
    assert!(got.starts_with(b"HTTP/1.1 101"));
    stream
}

fn take<const N: usize>(stream: &mut TcpStream) -> [u8; N] {
    let mut bytes = [0; N];
    stream.read_exact(&mut bytes).unwrap();
    bytes
}

/// The record key of the post that comes next, or the kind of the message if it is
/// none.
pub fn hears(stream: &mut TcpStream) -> String {
    let [kind, length] = take(stream);
    assert_eq!(kind, 0x82, "one binary frame");
    let length = match length {
        126 => usize::from(u16::from_be_bytes(take(stream))),
        length => usize::from(length),
    };
    let mut frame = vec![0; length];
    stream.read_exact(&mut frame).unwrap();
    // Two values, one after the other: the header and the body.
    let body = (1..length)
        .find(|n| Value::decode(&frame[..*n]).is_ok())
        .unwrap();
    let (header, body) = (Value::decode(&frame[..body]), Value::decode(&frame[body..]));
    if let Some(Value::Array(ops)) = body.unwrap().get("ops")
        && let Some(Value::Text(path)) = ops.first().and_then(|op| op.get("path"))
    {
        return path.rsplit('/').next().unwrap().to_owned();
    }
    format!("{:?}", header.unwrap().get("t"))
}
