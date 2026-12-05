//! Review of 72dbb28: the store now refuses `create_account` and
//! `set_identity` while writes are closed. `create-account --handle`
//! (crates/cli/src/main.rs, `create_plc_account`) sends the new DID's first
//! operation to the PLC directory and only then makes the account. While
//! the box is waking (until `wake` passes, which on a clock it does not
//! trust can be a long time) or winding down, the operation goes out for
//! good and the account is refused: the DID names this server and a
//! signing key that existed only in the command's memory. Each try
//! publishes another DID. Before 72dbb28 the command worked whatever the
//! state.
//!
//! This is the order review 11 found for a handle taken here, fixed then by
//! looking before anything is sent (`moving::handle_free`). `move-in
//! --token` (the operation sent, then `keep_identity` and `activate`
//! refused, leaving the account deactivated here with the directory naming
//! this server) and `move-out` (`keep_identity` refused after the
//! directory names the new server, so `activateAccount` there is never
//! asked and the account is active nowhere) have the same order; this test
//! takes the simplest of the three.
//!
//! What is asked: a refusal for writes closed comes before anything is
//! sent to the directory.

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

fn solarpds(dir: &TempDir, args: &[&str]) -> Output {
    program().current_dir(&dir.0).args(args).output().unwrap()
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
/// review11_handle_taken_after_directory.rs.
fn stand_in_directory() -> (String, Sent) {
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

/// A new store in the given state, as `serve --waking` leaves it at boot
/// or `wind-down` before a halt.
fn store_in(dir: &TempDir, state: PowerState) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.set_power(state, None, now_micros()).unwrap();
}

fn create(dir: &TempDir, url: &str) -> Output {
    solarpds(
        dir,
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

#[test]
fn an_account_refused_for_writes_closed_publishes_no_did() {
    for state in [PowerState::Waking, PowerState::WindingDown] {
        let dir = TempDir::new(&format!("review18-published-{}", state.name()));
        store_in(&dir, state);
        let (url, sent) = stand_in_directory();
        let made = create(&dir, &url);
        let published = sent.lock().unwrap().len();
        let accounts = text(&solarpds(&dir, &["accounts", "s.db"]));
        assert!(
            made.status.success() || published == 0,
            "while {}, create-account published {published} DID(s) naming this server and \
             then failed: {}\naccounts here:\n{accounts}",
            state.name(),
            text(&made)
        );
    }
}

/// The control: awake, the account is made and one DID published.
#[test]
fn control_awake_one_did_one_account() {
    let dir = TempDir::new("review18-published-control");
    store_in(&dir, PowerState::Awake);
    let (url, sent) = stand_in_directory();
    let made = create(&dir, &url);
    assert!(made.status.success(), "{}", text(&made));
    assert_eq!(sent.lock().unwrap().len(), 1);
}
