//! Review of 57ac6fc: `create-account --handle` now looks at the power
//! state before it sends the new DID's first operation to the PLC
//! directory (`moving::writes_open`), and refuses while writes are closed.
//! The look is taken once, before two round trips to the directory (the
//! operation sent, then read back); the account is made only after them.
//! A `wind-down` in between, as the supervisor runs at 15% whatever the
//! operator is doing, closes writes after the look: the operation is
//! published for good, names this server and a signing key that existed
//! only in the command's memory, and the store refuses the account. This
//! is finding 1 of the review of 72dbb28 with its window narrowed from
//! "whenever writes are closed" to the time the directory takes to answer.
//!
//! The stand-in directory runs `solarpds wind-down` when the operation
//! arrives, before it answers.
//!
//! What is asked: a DID this command published has its account here, with
//! the key the DID names, so that the account can be finished once writes
//! open; or the command succeeded.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_store::{PowerState, Store};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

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

fn solarpds_in(dir: &PathBuf, args: &[&str]) -> Output {
    program().current_dir(dir).args(args).output().unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn now_micros() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros(),
    )
    .unwrap()
}

type Sent = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

/// A PLC directory on this machine that keeps what it is sent and gives
/// each DID's operations back at `/<did>/log`, as in
/// review18_published_then_refused.rs. With `wind_down_in`, it runs
/// `solarpds wind-down s.db` there when an operation comes, before it
/// answers: the battery reaching 15% while the directory is asked.
fn stand_in_directory(wind_down_in: Option<PathBuf>) -> (String, Sent) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let kept: Sent = Arc::new(Mutex::new(Vec::new()));
    let ops = kept.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 4096];
            let end = loop {
                if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    break at;
                }
                let n = stream.read(&mut piece).unwrap();
                assert!(n > 0);
                got.extend_from_slice(&piece[..n]);
            };
            let head = String::from_utf8(got[..end].to_vec()).unwrap();
            let length: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0);
            let mut body = got[end + 4..].to_vec();
            while body.len() < length {
                let n = stream.read(&mut piece).unwrap();
                body.extend_from_slice(&piece[..n]);
            }
            let mut words = head.split(' ');
            let (method, path) = (words.next().unwrap(), words.next().unwrap());
            let (status, answer) = match (method, path.strip_suffix("/log")) {
                ("POST", _) => {
                    let op: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    ops.lock().unwrap().push((path[1..].to_owned(), op));
                    if let Some(dir) = &wind_down_in {
                        let wound = solarpds_in(dir, &["wind-down", "s.db"]);
                        assert!(wound.status.success(), "{}", text(&wound));
                    }
                    ("200 OK", String::new())
                }
                ("GET", Some(did)) => {
                    let log: Vec<serde_json::Value> = ops
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|(d, _)| d == &did[1..])
                        .map(|(_, op)| op.clone())
                        .collect();
                    ("200 OK", serde_json::to_string(&log).unwrap())
                }
                _ => ("404 Not Found", String::new()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (url, kept)
}

/// A new store, awake: writes open when `create-account` looks.
fn store_awake(dir: &TempDir) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    store
        .set_power(PowerState::Awake, None, now_micros())
        .unwrap();
}

fn create(dir: &TempDir, url: &str) -> Output {
    solarpds_in(
        &dir.0,
        &[
            "create-account",
            "s.db",
            "--handle",
            "me.example.com",
            "--hostname",
            "pds.example.com",
            "--plc",
            url,
        ],
    )
}

/// The DIDs published, and which of them have an account here with a
/// signing key.
fn published_and_kept(dir: &TempDir, sent: &Sent) -> Vec<(String, bool)> {
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    sent.lock()
        .unwrap()
        .iter()
        .map(|(did, _)| {
            let kept = store
                .account(did)
                .unwrap()
                .is_some_and(|account| store.signing_key_public(&account).unwrap().is_some());
            (did.clone(), kept)
        })
        .collect()
}

#[test]
fn a_wind_down_while_the_directory_answers_leaves_no_did_without_its_account() {
    let dir = TempDir::new("review19-wind-down-publishing");
    store_awake(&dir);
    let (url, sent) = stand_in_directory(Some(dir.0.clone()));
    let made = create(&dir, &url);
    let published = published_and_kept(&dir, &sent);
    let state = Store::open_existing(&dir.file("s.db"))
        .unwrap()
        .power()
        .unwrap()
        .state;
    assert_eq!(published.len(), 1, "{}", text(&made));
    assert!(
        made.status.success() || published.iter().all(|(_, kept)| *kept),
        "create-account published {:?} naming this server, the store is {}, and the DID's \
         signing key is nowhere: {}",
        published,
        state.name(),
        text(&made)
    );
}

/// The control: the same directory with no wind-down; one DID published,
/// and its account here.
#[test]
fn control_with_no_wind_down_one_did_and_its_account() {
    let dir = TempDir::new("review19-wind-down-publishing-control");
    store_awake(&dir);
    let (url, sent) = stand_in_directory(None);
    let made = create(&dir, &url);
    assert!(made.status.success(), "{}", text(&made));
    let published = published_and_kept(&dir, &sent);
    assert_eq!(published.len(), 1);
    assert!(published[0].1, "{published:?}");
}
