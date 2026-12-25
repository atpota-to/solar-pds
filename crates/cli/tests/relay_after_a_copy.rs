//! A relay that comes back once a copy of the store was put back, with the
//! program itself: what the relay hears, what the log says of one that is
//! turned away, and that the command which the log names has it read on.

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
use solarpds_store::Store;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:rrrrrrrrrrrrrrrrrrrrrrrr";
const DAY: u64 = 24 * 60 * 60 * 1_000_000;

/// The command to run the program with, under an emulator if there is one.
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

/// The server, stopped however the test ends.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Another handle for the account at `now`, by `solarpds identity` in all but
/// the clock: the number of its event.
fn announce(store: &Store, handle: &str, now: u64) -> i64 {
    let key = SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap();
    let json = format!(
        r##"{{"id":"{DID}","verificationMethod":[{{"id":"#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key.public().to_multikey()
    );
    let mut document = Vec::new();
    let value = solarpds_drisl::from_json(json.as_bytes()).unwrap();
    assert!(value.encode(&mut document));
    store
        .set_identity(DID, Some(handle), &document, now)
        .unwrap();
    store.newest_event().unwrap()
}

/// Asks for the firehose after `cursor`, as a relay of this name behind a
/// proxy. Its answer is left to be read.
fn relay(address: &str, cursor: i64) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos?cursor={cursor} HTTP/1.1\r\nHost: pds.test\r\n\
         User-Agent: a-relay/2\r\nX-Forwarded-For: 203.0.113.77\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    stream
}

/// Reads until `what` has come.
fn hears(stream: &mut TcpStream, what: &str) {
    let mut got = Vec::new();
    let mut piece = [0u8; 4096];
    while !got.windows(what.len()).any(|w| w == what.as_bytes()) {
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "ended before {what}");
        got.extend_from_slice(&piece[..n]);
    }
}

#[test]
fn a_relay_goes_on_after_a_copy_is_put_back_and_the_log_says_when_it_cannot() {
    let dir = TempDir::new("cli-relay-copy");
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(since.as_micros()).unwrap();
    // A copy a week old, and a relay that has read what came after it.
    let key = SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap();
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key, now - 9 * DAY).unwrap();
    let copied = announce(&store, "copied.test", now - 7 * DAY);
    drop(store);
    std::fs::copy(dir.file("s.db"), dir.file("copy.db")).unwrap();
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let read = announce(&store, "lost.test", now - DAY);
    // Then the clock was a year ahead for a moment.
    let ahead = announce(&store, "ahead.test", now + 365 * DAY);
    drop(store);

    let child = program()
        .current_dir(&dir.0)
        .args(["serve", "copy.db", "--hostname", "pds.test", "--listen"])
        .arg("127.0.0.1:0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let mut line = String::new();
    BufReader::new(running.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line.trim().strip_prefix("listening on ").unwrap();

    let mut goes_on = relay(address, read);
    hears(&mut goes_on, "HTTP/1.1 101");
    let store = Store::open_existing(&dir.file("copy.db")).unwrap();
    announce(&store, "after.test", now);
    hears(&mut goes_on, "after.test");

    // What is said of one that stands where the clock was wrong is written
    // before it is told. It comes back each time it is asked to, and is no news
    // then.
    for _ in 0..3 {
        let mut turned_away = relay(address, ahead);
        hears(&mut turned_away, "FutureCursor");
    }
    // What the line says to do, while the server runs.
    let output = program()
        .current_dir(&dir.0)
        .args(["number-past", "copy.db", &ahead.to_string()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let mut led_on = relay(address, ahead);
    hears(&mut led_on, "HTTP/1.1 101");
    announce(&store, "then.test", now);
    hears(&mut led_on, "then.test");
    let _ = running.0.kill();
    let mut said = String::new();
    let mut errors = running.0.stderr.take().unwrap();
    errors.read_to_string(&mut said).unwrap();
    let lines: Vec<&str> = said
        .lines()
        .filter(|l| l.contains("FutureCursor"))
        .collect();
    let [line] = lines[..] else {
        panic!("not one line: {said}");
    };
    let begins = "solarpds: a reader of the firehose at 203.0.113.77 (\"a-relay/2\") was turned \
                  away with FutureCursor. ";
    assert!(line.starts_with(begins), "{line}");
    assert!(line.contains(&format!("after event {ahead}, ")), "{line}");
    let command = format!("`solarpds number-past <store> {ahead}`");
    assert!(line.contains(&command), "{line}");
    assert!(copied < read && read < ahead);
}
