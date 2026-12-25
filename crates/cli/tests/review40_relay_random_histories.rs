//! Review 40: random histories of the program and a relay that reads it, with
//! the clock right. It holds, and is worth keeping.
//!
//! The program is killed with `kill -9` and started again, a copy of the store
//! is made and put back later, a new store is begun under the same name, and
//! the relay loses its connection and is started again itself, while posts are
//! written all the time. The relay is a model of Bluesky's as its code has it
//! (indigo, `cmd/relay/relay`), and as it was seen to do in a closed network:
//!
//! - it comes with no cursor until it has read something, and hears then of
//!   what is new;
//! - while it runs, it comes back with the highest number it has read, or the
//!   one before that; started again, with the last one it wrote down;
//! - it drops a commit whose revision is not later than the last it sent on;
//! - `FutureCursor` ends it.
//!
//! Every post in the store that is there at the end, written since the relay
//! first came, has to have come out behind it once. One kind is let off: posts
//! that the relay had not read when a copy with them in it was made, and that
//! are put back with it once the relay has read later ones from another store.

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
use solarpds_store::{RecordWrite, Store};
use solarpds_testkit::Rng;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:rrrrrrrrrrrrrrrrrrrrrrrr";
const HISTORIES: u64 = 40;
const STEPS: u64 = 40;

fn program() -> Command {
    match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    }
}

/// The server, and where it listens.
struct Running(Child, String);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(store: &Path) -> Running {
    let mut child = program()
        .arg("serve")
        .arg(store)
        .args(["--hostname", "pds.test", "--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line.trim().strip_prefix("listening on ").unwrap();
    Running(child, address.to_owned())
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

fn new_store(path: &Path) {
    let key = SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap();
    let store = Store::open(path).unwrap();
    store.create_account(DID, &key, now()).unwrap();
}

/// Removes a store that no program has open any more, with what is beside it.
fn remove(path: &Path) {
    for end in ["", "-wal", "-shm", ".poke"] {
        let _ = std::fs::remove_file(format!("{}{end}", path.display()));
    }
}

/// A copy, as SQLite makes one while the store is in use.
fn copy(from: &Path, to: &Path) {
    remove(to);
    let conn = rusqlite::Connection::open(from).unwrap();
    conn.execute("VACUUM INTO ?1", [to.to_str().unwrap()])
        .unwrap();
    std::fs::set_permissions(to, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
}

fn post(path: &Path, n: u64) -> String {
    let mut record = Vec::new();
    Encoder::new(&mut record)
        .map(1)
        .text("$type")
        .text("app.bsky.feed.post");
    let rkey = format!("post-{n}");
    let create = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: &rkey,
        record: &record,
    };
    let store = Store::open_existing(path).unwrap();
    store.write(DID, &[create], now()).unwrap();
    rkey
}

/// The relay as it runs, and what it has written down for its next start.
#[derive(Default)]
struct Relay {
    stream: Option<TcpStream>,
    /// The cursor it comes back with while it runs.
    cursor: i64,
    /// The last two numbers it has read, the newer one second.
    read: [i64; 2],
    /// The revision of the last commit it sent on.
    rev: String,
    /// The posts it sent on, in order.
    out: Vec<String>,
    /// What has happened, for the words when it goes wrong.
    said: String,
}

impl Relay {
    fn connect(&mut self, address: &str) {
        self.lose(0);
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let query = match self.cursor {
            0 => String::new(),
            cursor => format!("?cursor={cursor}"),
        };
        write!(
            stream,
            "GET /xrpc/com.atproto.sync.subscribeRepos{query} HTTP/1.1\r\nHost: pds.test\r\n\
             Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut one = [0];
            stream.read_exact(&mut one).unwrap();
            head.push(one[0]);
        }
        assert!(head.starts_with(b"HTTP/1.1 101"));
        self.stream = Some(stream);
    }

    /// The connection is lost: it goes on from the last number it has read, or
    /// from `behind` before that, and only if that is a higher one.
    fn lose(&mut self, behind: usize) {
        if self.stream.take().is_some() {
            self.cursor = self.cursor.max(self.read[1 - behind]);
        }
    }

    /// The relay is started again, and goes on from what it wrote down.
    fn restart(&mut self, behind: usize) {
        self.stream = None;
        self.cursor = self.read[1 - behind];
    }

    /// Reads until it has read this post.
    fn read_to(&mut self, rkey: &str) {
        while self.message().as_deref() != Some(rkey) {}
    }

    /// The post in the next message, if there is one in it.
    fn message(&mut self) -> Option<String> {
        let stream = self.stream.as_mut().unwrap();
        let mut head = [0; 2];
        if let Err(e) = stream.read_exact(&mut head) {
            panic!("{e}, having read {:?}, {}", self.read, self.said);
        }
        assert_eq!(head[0], 0x82, "one binary frame, {}", self.said);
        let length = match head[1] {
            126 => {
                let mut two = [0; 2];
                stream.read_exact(&mut two).unwrap();
                usize::from(u16::from_be_bytes(two))
            }
            n => usize::from(n),
        };
        let mut payload = vec![0; length];
        stream.read_exact(&mut payload).unwrap();
        let split = (1..length)
            .find(|&n| Value::decode(&payload[..n]).is_ok())
            .unwrap();
        let body = Value::decode(&payload[split..]).unwrap();
        let Some(&Value::Int(seq)) = body.get("seq") else {
            panic!("no event: {body:?}");
        };
        self.read = [self.read[1], seq];
        let Some(Value::Array(ops)) = body.get("ops") else {
            return None;
        };
        let (Some(Value::Text(rev)), [op]) = (body.get("rev"), &ops[..]) else {
            return None;
        };
        let Some(Value::Text(path)) = op.get("path") else {
            panic!("{op:?}");
        };
        let rkey = path.rsplit('/').next().unwrap().to_owned();
        if *rev > self.rev {
            self.rev.clone_from(rev);
            self.out.push(rkey.clone());
        }
        Some(rkey)
    }
}

#[test]
fn every_post_gets_out_once_whatever_becomes_of_the_store() {
    for seed in 0..HISTORIES {
        let mut rng = Rng::new(seed);
        let dir = TempDir::new(&format!("cli-review40-{seed}"));
        let (path, saved) = (dir.file("s.db"), dir.file("copy.db"));
        new_store(&path);
        let mut server = serve(&path);
        let mut relay = Relay::default();
        relay.connect(&server.1);
        // What the store has, and what the copy has.
        // Two posts, since a relay that has read only one event may come back
        // without a cursor, as if it had read none.
        let mut here = vec![post(&path, 100), post(&path, 101)];
        relay.read_to(&here[1]);
        let mut there: Option<Vec<String>> = None;
        let mut lost: Vec<String> = Vec::new();
        relay.said = format!("seed {seed}");
        for n in 1..=STEPS {
            let step = rng.below(12);
            write!(relay.said, " {n}:{step}").unwrap();
            match step {
                0 => {
                    drop(server);
                    server = serve(&path);
                    relay.lose(usize::from(rng.below(2) == 0));
                    relay.connect(&server.1);
                }
                1 => {
                    copy(&path, &saved);
                    there = Some(here.clone());
                }
                2 | 3 => {
                    let again = if step == 2 { there.clone() } else { None };
                    if step == 2 && again.is_none() {
                        continue;
                    }
                    drop(server);
                    remove(&path);
                    match again {
                        Some(posts) => {
                            copy(&saved, &path);
                            // What the relay had not read of it, when it has read
                            // something later from another store since, is lost.
                            let store = Store::open_existing(&path).unwrap();
                            if relay.read[1] > store.newest_event().unwrap() {
                                lost.extend(
                                    posts.iter().filter(|p| !relay.out.contains(p)).cloned(),
                                );
                            }
                            here = posts;
                        }
                        None => {
                            new_store(&path);
                            here = Vec::new();
                        }
                    }
                    relay.lose(usize::from(rng.below(2) == 0));
                    // Before the server is there, or before the relay is back.
                    if rng.below(2) == 0 {
                        here.push(post(&path, 1000 + n));
                    }
                    server = serve(&path);
                    if rng.below(2) == 0 {
                        here.push(post(&path, 2000 + n));
                    }
                    relay.connect(&server.1);
                }
                4 => relay.lose(usize::from(rng.below(2) == 0)),
                5 => {
                    relay.restart(usize::from(rng.below(2) == 0));
                    relay.connect(&server.1);
                }
                6 if relay.stream.is_none() => relay.connect(&server.1),
                7 if relay.stream.is_some() && !here.is_empty() => {
                    let last = here.last().unwrap();
                    if !relay.out.contains(last) && !lost.contains(last) {
                        relay.read_to(last);
                    }
                }
                _ => here.push(post(&path, n)),
            }
        }
        let last = post(&path, 9999);
        here.push(last.clone());
        relay.connect(&server.1);
        relay.read_to(&last);
        let said = &relay.said;
        for post in here.iter().filter(|post| !lost.contains(post)) {
            let times = relay.out.iter().filter(|p| *p == post).count();
            assert_eq!(times, 1, "{post}, {said}");
        }
        let mut once = relay.out.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), relay.out.len(), "{said}");
    }
}
