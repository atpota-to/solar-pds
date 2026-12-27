//! Review 41: two readers of the firehose that are turned away with the same cursor.
//!
//! What to do about a reader that is turned away depends on who it is: the line in
//! the server's log names the command that has a relay read on, "for a relay you
//! have asked, and for nobody else", and says to ask that relay again. But when this
//! was reviewed the same cursor was said once a day whoever brought it, and all who
//! had read everything here bring the same one: two relays that `--crawl` names, or a
//! relay and somebody's own program. So only the first to come back was ever named.
//! If that was somebody whom the owner had not asked, the line said to do nothing,
//! and nothing said that the relay was turned away as well.
//!
//! Now the line is said once a day for each reader, as far as they can be told apart
//! by their address.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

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

/// Asks for the firehose after `cursor`, as a reader of this name and address
/// behind a proxy. Its answer is left to be read.
fn reader(server: &str, cursor: i64, agent: &str, at: &str) -> TcpStream {
    let mut stream = TcpStream::connect(server).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos?cursor={cursor} HTTP/1.1\r\nHost: pds.test\r\n\
         User-Agent: {agent}\r\nX-Forwarded-For: {at}\r\n\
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
fn each_reader_that_is_turned_away_is_named_though_another_had_the_same_cursor() {
    let dir = TempDir::new("cli-two-turned-away");
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(since.as_micros()).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap();
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key, now).unwrap();
    let child = program()
        .current_dir(&dir.0)
        .args(["serve", "s.db", "--hostname", "pds.test", "--listen"])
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

    // Both had read everything that was written while the clock was ahead.
    let ahead = i64::try_from(now + 30 * DAY).unwrap();
    let readers = [
        ("my-own-reader/1", "198.51.100.4"),
        ("indigo-relay (atproto-relay)", "203.0.113.77"),
    ];
    // Each comes back, and once more, as after the next ask.
    for _ in 0..2 {
        for (agent, at) in readers {
            hears(&mut reader(address, ahead, agent, at), "FutureCursor");
        }
    }
    let _ = running.0.kill();
    let mut said = String::new();
    let mut errors = running.0.stderr.take().unwrap();
    errors.read_to_string(&mut said).unwrap();
    for (agent, at) in readers {
        let named = format!("at {at} (\"{agent}\") was turned away");
        let lines = said.lines().filter(|l| l.contains(&named)).count();
        assert_eq!(lines, 1, "lines that name {agent}, in: {said}");
    }
}
