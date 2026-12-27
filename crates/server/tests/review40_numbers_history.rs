//! Review of the event numbers by the clock, at the level of the server: a
//! random history of two programs writing to one store, with a clock that jumps
//! both ways, trimming by age, and readers over real sockets that stop, go away
//! and come back with the last number they read, or with one that this store
//! never gave out.
//!
//! What has to hold, whatever the clock does: between two events a reader hears
//! of there is none that it was not told about, it hears of none twice, it is
//! told `OutdatedCursor` exactly when there was one that is gone, and it is
//! never told `FutureCursor` for a number that this store gave out.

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
use solarpds_testkit::Rng;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:hhhhhhhhhhhhhhhhhhhhhhhh";
const MINUTE: u64 = 60 * 1_000_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x68; 32]).unwrap()
}

/// The machine's clock, which is what the server judges a cursor by.
fn clock() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

/// What a reader is sent.
#[derive(Debug, PartialEq, Eq)]
enum Heard {
    Event(i64),
    Outdated,
    Future,
}

/// A reader of the firehose, with a connection or without.
struct Reader {
    stream: Option<TcpStream>,
    pending: Vec<u8>,
    /// Every event after this one is still to be heard of.
    after: i64,
    /// Whether it was just told that it missed something.
    told: bool,
}

impl Reader {
    fn connect(&mut self, address: SocketAddr, query: &str) {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        write!(
            stream,
            "GET /xrpc/com.atproto.sync.subscribeRepos{query} HTTP/1.1\r\nHost: a\r\n\
             Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        self.stream = Some(stream);
        self.pending.clear();
        self.told = false;
        let end = loop {
            if let Some(at) = self.pending.windows(4).position(|w| w == b"\r\n\r\n") {
                break at;
            }
            assert!(self.more(), "closed during the handshake");
        };
        let head = String::from_utf8_lossy(&self.pending[..end]).into_owned();
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        self.pending.drain(..end + 4);
    }

    fn more(&mut self) -> bool {
        let mut piece = [0u8; 65536];
        match self.stream.as_mut().unwrap().read(&mut piece) {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                panic!("there is an event after {}, and it never came", self.after)
            }
            Ok(0) | Err(_) => false,
            Ok(n) => {
                self.pending.extend_from_slice(&piece[..n]);
                true
            }
        }
    }

    /// The next message, or `None` if the connection ended.
    fn message(&mut self) -> Option<Heard> {
        loop {
            if let Some((at, len)) = frame_at(&self.pending)
                && self.pending.len() >= at + len
            {
                let payload: Vec<u8> = self.pending[at..at + len].to_vec();
                self.pending.drain(..at + len);
                return Some(said(&payload));
            }
            if !self.more() {
                return None;
            }
        }
    }
}

/// Where the first frame's payload begins, and how long it is.
fn frame_at(bytes: &[u8]) -> Option<(usize, usize)> {
    let short = usize::from(*bytes.get(1)?);
    match short {
        126 => Some((
            4,
            usize::from(u16::from_be_bytes([*bytes.get(2)?, *bytes.get(3)?])),
        )),
        127 => {
            let long = bytes.get(2..10)?.try_into().unwrap();
            Some((10, usize::try_from(u64::from_be_bytes(long)).unwrap()))
        }
        n => Some((2, n)),
    }
}

fn said(payload: &[u8]) -> Heard {
    let split = (1..payload.len().min(64))
        .find(|&n| Value::decode(&payload[..n]).is_ok())
        .expect("no header");
    let header = Value::decode(&payload[..split]).unwrap();
    let body = Value::decode(&payload[split..]).unwrap();
    if header.get("op") == Some(&Value::Int(-1)) {
        assert_eq!(body.get("error"), Some(&Value::Text("FutureCursor".into())));
        return Heard::Future;
    }
    if header.get("t") == Some(&Value::Text("#info".into())) {
        assert_eq!(
            body.get("name"),
            Some(&Value::Text("OutdatedCursor".into()))
        );
        return Heard::Outdated;
    }
    match body.get("seq") {
        Some(Value::Int(seq)) => Heard::Event(*seq),
        other => panic!("{other:?}"),
    }
}

struct World {
    rng: Rng,
    address: SocketAddr,
    /// Two programs that have the store open beside the server.
    writers: [Store; 2],
    /// The number of every event there ever was.
    all: Vec<i64>,
    now: u64,
    /// Whether the clock is the machine's own, and right.
    is_right: bool,
    posts: u64,
    told: usize,
    gaps: usize,
    ahead: usize,
}

impl World {
    /// What the clock says to whoever writes next.
    fn clock(&mut self) -> u64 {
        if self.is_right {
            return clock();
        }
        match self.rng.below(60) {
            0 => self.now - self.rng.below(10) * MINUTE,
            1 => self.now - self.rng.below(9) * DAY,
            2 => self.rng.below(2 * DAY),
            3 => self.now + self.rng.below(10) * MINUTE,
            4 => self.now + self.rng.below(20) * DAY,
            5..=7 => {
                self.now += self.rng.below(5) * DAY;
                self.now
            }
            _ => {
                self.now += self.rng.below(5 * MINUTE);
                self.now
            }
        }
    }

    fn write(&mut self, size: usize) {
        let now = self.clock();
        let writer = self.rng.index(2);
        let store = &self.writers[writer];
        self.posts += 1;
        let seq = if self.rng.below(5) == 0 {
            // No commit, so nothing is trimmed.
            let handle = format!("h{}.test", self.posts);
            store
                .set_identity(DID, Some(&handle), &document(), now)
                .unwrap();
            store.newest_event().unwrap()
        } else {
            let mut record = Vec::new();
            Encoder::new(&mut record)
                .map(2)
                .text("text")
                .text(&"x".repeat(size))
                .text("$type")
                .text("app.bsky.feed.post");
            let rkey = format!("k{}", self.posts);
            let create = RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey: &rkey,
                record: &record,
            };
            store.write(DID, &[create], now).unwrap().seq.unwrap()
        };
        assert!(seq > *self.all.last().unwrap(), "a number went back");
        self.all.push(seq);
    }

    /// One message to this reader, judged. `false` if the connection ended.
    fn hear(&mut self, reader: &mut Reader) -> bool {
        match reader.message() {
            None => {
                reader.stream = None;
                false
            }
            Some(Heard::Future) => {
                panic!("turned away at {}, a number of this store", reader.after)
            }
            Some(Heard::Outdated) => {
                assert!(!reader.told, "told twice in a row");
                reader.told = true;
                self.told += 1;
                true
            }
            Some(Heard::Event(seq)) => {
                assert!(seq > reader.after, "{seq} again, after {}", reader.after);
                assert!(
                    self.all.binary_search(&seq).is_ok(),
                    "{seq} was never given out"
                );
                let between = self
                    .all
                    .iter()
                    .filter(|&&n| n > reader.after && n < seq)
                    .count();
                assert_eq!(
                    reader.told,
                    between > 0,
                    "after {} came {seq}, and {between} events are between them",
                    reader.after
                );
                self.gaps += usize::from(between == 0 && seq > reader.after + 1);
                reader.after = seq;
                reader.told = false;
                true
            }
        }
    }

    /// Comes back with the last number it read, or with something else.
    fn connect(&mut self, reader: &mut Reader) {
        let newest = *self.all.last().unwrap();
        let cursor = match self.rng.below(12) {
            0 => {
                reader.connect(self.address, "");
                reader.after = newest;
                return;
            }
            1 => -i64::try_from(self.rng.below(5)).unwrap(),
            // Beside one that there was.
            2 | 3 => {
                let near = self.all[self.rng.index(self.all.len())];
                near + i64::try_from(self.rng.below(3)).unwrap() - 1
            }
            // From another store: past everything here.
            4 | 5 => {
                let to = i64::try_from(clock()).unwrap();
                if to <= newest {
                    reader.after
                } else {
                    self.ahead += 1;
                    to - i64::try_from(self.rng.below(MINUTE)).unwrap() + 3 * 60 * 1_000_000
                }
            }
            _ => reader.after,
        };
        reader.connect(self.address, &format!("?cursor={cursor}"));
        reader.after = cursor.min(newest);
    }
}

fn document() -> Vec<u8> {
    let json = format!(
        r##"{{"id":"{DID}","verificationMethod":[{{"id":"#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(json.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    bytes
}

/// A server on the store at `path`, which goes on until the test program ends.
fn serving(path: &Path) -> SocketAddr {
    let app = App::new(
        Store::open_existing(path).unwrap(),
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

/// The two programs that write to it beside the server.
fn writers(path: &Path) -> [Store; 2] {
    [
        Store::open_existing(path).unwrap(),
        Store::open_existing(path).unwrap(),
    ]
}

fn numbers(store: &Store) -> Vec<i64> {
    let events = store.events_after(0, 1_000_000).unwrap();
    events.into_iter().map(|(seq, _)| seq).collect()
}

fn history(seed: u64, steps: usize) -> (usize, usize, usize) {
    let dir = TempDir::new(&format!("review40-history-{seed}"));
    let path = dir.file("s.db");
    // Long enough ago that most numbers are not past the server's own clock.
    let start = clock() - 60 * DAY;
    let store = Store::open(&path).unwrap();
    store.create_account(DID, &key(), start).unwrap();
    let all = numbers(&store);
    drop(store);
    let address = serving(&path);
    let mut world = World {
        rng: Rng::new(seed),
        address,
        writers: writers(&path),
        all,
        now: start,
        is_right: false,
        posts: 0,
        told: 0,
        gaps: 0,
        ahead: 0,
    };
    let mut readers: Vec<Reader> = (0..3)
        .map(|_| Reader {
            stream: None,
            pending: Vec::new(),
            after: 0,
            told: false,
        })
        .collect();
    for _ in 0..steps {
        let which = world.rng.index(readers.len());
        let reader = &mut readers[which];
        match world.rng.below(30) {
            // More than fits between the two ends, so that a reader that does
            // not read is overtaken on the way.
            0 => {
                for _ in 0..90 {
                    world.write(100_000);
                }
            }
            1 => {
                for _ in 0..70 {
                    world.write(10);
                }
            }
            2..=12 => world.write(10),
            13..=15 => reader.stream = None,
            16..=20 if reader.stream.is_none() => world.connect(reader),
            _ if reader.stream.is_some() => {
                let most = world.rng.below(40);
                for _ in 0..most {
                    if reader.after >= *world.all.last().unwrap() || !world.hear(reader) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    // All of them come as far as there is anything.
    world.write(10);
    let last = *world.all.last().unwrap();
    for reader in &mut readers {
        while reader.after < last {
            if reader.stream.is_none() {
                reader.connect(address, &format!("?cursor={}", reader.after));
            }
            world.hear(reader);
        }
    }
    let conn = rusqlite::Connection::open(&path).unwrap();
    let (kept, counted): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT seq FROM sqlite_sequence WHERE name = 'event_kept'),
                    (SELECT count(*) FROM event)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(kept, counted);
    (world.told, world.gaps, world.ahead)
}

/// Holds.
#[test]
fn a_reader_hears_of_everything_once_or_is_told_whatever_the_clock_does() {
    let seeds = std::env::var("REVIEW40_SEEDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(4);
    let (mut told, mut gaps, mut ahead) = (0, 0, 0);
    for seed in 0..seeds {
        let seen = history(0x4000 + seed, 250);
        told += seen.0;
        gaps += seen.1;
        ahead += seen.2;
    }
    assert!(
        told > 10 && gaps > 100 && ahead > 2,
        "{told} {gaps} {ahead}"
    );
}

/// Holds. Copies are taken now and then and put back later, as a rule not the
/// last one, with the clock right. A relay remembers its number across all of
/// them, and hears of everything that is written after a copy was put back.
#[test]
fn a_relay_hears_of_everything_written_after_a_copy_is_put_back() {
    let dir = TempDir::new("review40-copies-back");
    let mut path = dir.file("s0.db");
    let store = Store::open(&path).unwrap();
    store
        .create_account(DID, &key(), clock() - 2 * DAY)
        .unwrap();
    let all = numbers(&store);
    drop(store);
    let mut world = World {
        rng: Rng::new(0x4040),
        address: serving(&path),
        writers: writers(&path),
        all,
        now: 0,
        is_right: true,
        posts: 0,
        told: 0,
        gaps: 0,
        ahead: 0,
    };
    let mut relay = Reader {
        stream: None,
        pending: Vec::new(),
        after: 0,
        told: false,
    };
    // The highest number it has read, in whichever store.
    let mut cursor = 0;
    let mut copies: Vec<std::path::PathBuf> = Vec::new();
    let mut put_back = 0;
    for step in 0..400 {
        match world.rng.below(20) {
            0 => {
                let copy = dir.file(&format!("copy{step}.db"));
                world.writers[0].checkpoint().unwrap();
                std::fs::copy(&path, &copy).unwrap();
                copies.push(copy);
            }
            1 if !copies.is_empty() => {
                let copy = &copies[world.rng.index(copies.len())];
                path = dir.file(&format!("s{step}.db"));
                std::fs::copy(copy, &path).unwrap();
                world.address = serving(&path);
                world.writers = writers(&path);
                world.all = numbers(&world.writers[0]);
                relay.stream = None;
                put_back += 1;
            }
            2..=9 => world.write(10),
            10 | 11 => relay.stream = None,
            12 | 13 if relay.stream.is_none() => {
                let newest = *world.all.last().unwrap();
                relay.connect(world.address, &format!("?cursor={cursor}"));
                relay.after = cursor.min(newest);
            }
            _ if relay.stream.is_some() => {
                while relay.after < *world.all.last().unwrap() {
                    assert!(world.hear(&mut relay), "the connection ended");
                    // What it hears of now is later than all it ever read.
                    assert!(relay.after > cursor, "{} after {cursor}", relay.after);
                    cursor = relay.after;
                }
            }
            _ => {}
        }
    }
    assert!(put_back > 5, "{put_back}");
    assert_eq!(world.told, 0);
}
