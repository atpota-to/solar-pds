//! Review of the step 3 fixes: a subscriber replaying old events loses the
//! ones that are trimmed before it reaches them, and is not told.
//!
//! Trimming now takes only from the front of the log, so the log has no
//! gap in it. But a subscriber's sender keeps its own place (`after`) and
//! asks for the events after it, a batch at a time. If writes trim events
//! past that place while the subscriber is still on its way to them, as a
//! reader catching up on a slow link is, the next batch starts later than
//! `after + 1`. The sender sends what it finds and says nothing:
//! `OutdatedCursor` is only checked when the subscription begins. Event
//! numbers are never skipped otherwise (they rise by one within a
//! transaction that either commits or leaves nothing), so a jump is always
//! a loss.
//!
//! The test writes 400 posts stamped with a time four days ago, subscribes
//! from cursor 0 with a client that reads the first event and then nothing
//! for a moment, so that the sender stops part way through its first batch, makes eight writes now
//! (each trims up to 64 old events), and then reads everything. The
//! numbers jump from the end of the first batch to the first event that was
//! not trimmed, with no `#info` frame between.
//!
//! Changed since: event numbers follow the clock and have gaps, so a jump is
//! no longer a loss by itself. What comes after an event is looked up in the
//! list of all there were.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_drisl::{Encoder, Value};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::{RecordWrite, Store};
use solarpds_syntax::Tid;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

const DID: &str = "did:plc:tttttttttttttttttttttttt";
const START: u64 = 1_800_000_000_000_000;
const DAY: u64 = 24 * 60 * 60 * 1_000_000;

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x49; 32]).unwrap()
}

fn post(store: &Store, n: u64, now: u64) -> i64 {
    // About 8 KB of text, so that a few dozen events fill the socket.
    let text = format!("post {n} ").repeat(1000);
    let mut record = Vec::new();
    Encoder::new(&mut record)
        .map(2)
        .text("text")
        .text(&text)
        .text("$type")
        .text("app.bsky.feed.post");
    let rkey = Tid::from_parts(START + n, 0).unwrap().to_string();
    store
        .write(
            DID,
            &[RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey: &rkey,
                record: &record,
            }],
            now,
        )
        .unwrap()
        .seq
        .unwrap()
}

fn start(path: &Path) -> SocketAddr {
    let store = Store::open_existing(path).unwrap();
    let app = App::new(
        store,
        Config {
            hostname: "pds.test".into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let limits = Limits::default();
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    address
}

struct Client {
    stream: TcpStream,
    pending: Vec<u8>,
}

impl Client {
    fn fill(&mut self, n: usize) -> bool {
        let mut piece = [0u8; 65536];
        while self.pending.len() < n {
            match self.stream.read(&mut piece) {
                Ok(0) | Err(_) => return false,
                Ok(got) => self.pending.extend_from_slice(&piece[..got]),
            }
        }
        true
    }

    /// The next message's type and `seq`, if one comes.
    fn message(&mut self) -> Option<(String, Option<i64>)> {
        if !self.fill(2) {
            return None;
        }
        let (len, at) = match self.pending[1] & 0x7f {
            126 => {
                assert!(self.fill(4));
                (
                    u16::from_be_bytes([self.pending[2], self.pending[3]]) as usize,
                    4,
                )
            }
            127 => {
                assert!(self.fill(10));
                (
                    u64::from_be_bytes(self.pending[2..10].try_into().unwrap()) as usize,
                    10,
                )
            }
            n => (n as usize, 2),
        };
        assert!(self.fill(at + len));
        let payload = self.pending[at..at + len].to_vec();
        self.pending.drain(..at + len);
        let split = (1..payload.len().min(64))
            .find(|&n| Value::decode(&payload[..n]).is_ok())
            .unwrap();
        let header = Value::decode(&payload[..split]).unwrap();
        let kind = match header.get("t") {
            Some(Value::Text(t)) => t.clone(),
            _ => "?".into(),
        };
        let body = Value::decode(&payload[split..]).ok();
        let seq = body.and_then(|b| match b.get("seq") {
            Some(Value::Int(n)) => Some(*n),
            _ => None,
        });
        Some((kind, seq))
    }
}

#[test]
fn a_reader_is_told_when_events_it_had_not_reached_were_trimmed() {
    let dir = TempDir::new("review4-trimmed-under-reader");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    for n in 0..400 {
        post(&store, n, START + n);
    }
    let mut all: Vec<i64> = store
        .events_after(0, 1000)
        .unwrap()
        .into_iter()
        .map(|(seq, _)| seq)
        .collect();
    let address = start(&path);

    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos?cursor=0 HTTP/1.1\r\nHost: a\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    let mut client = Client {
        stream,
        pending: Vec::new(),
    };
    let end = loop {
        if let Some(at) = client.pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let have = client.pending.len();
        assert!(client.fill(have + 1), "closed during the handshake");
    };
    assert!(client.pending.starts_with(b"HTTP/1.1 101"));
    client.pending.drain(..end + 4);
    // The first event, so the subscription is under way from cursor 0.
    let (_, first) = client.message().unwrap();
    assert_eq!(first, Some(all[0]));
    // The reader is slow: nothing more is read for a moment, and the sender
    // stops when the socket is full.
    std::thread::sleep(Duration::from_millis(500));
    // Four days on, eight writes trim the oldest events, up to 64 each.
    for n in 400..408 {
        all.push(post(&store, n, START + 4 * DAY + n));
    }
    let (_, newest) = store.event_range().unwrap().unwrap();

    let mut last = all[0];
    let mut told = false;
    while let Some((kind, seq)) = client.message() {
        if kind == "#info" {
            told = true;
            continue;
        }
        let seq = seq.unwrap();
        let next = all.iter().find(|&&one| one > last);
        assert!(
            Some(&seq) == next || told,
            "after event {last} came event {seq}: those from {next:?} on were trimmed before \
             this reader reached them, and it was not told"
        );
        last = seq;
        if seq == newest {
            break;
        }
    }
    assert_eq!(last, newest);
}
