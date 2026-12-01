//! `create-account --handle` (crates/cli/src/main.rs, `create_plc_account`)
//! sends the new DID's first operation to the PLC directory, then makes the
//! account, then gives it its handle and document. Whether the handle is
//! already another account's here is found out only at the last step, by
//! `set_identity`, after the DID has been published for good and the
//! account made. The command fails, but leaves behind a DID in the
//! directory that names this server and a handle it does not have, and an
//! account here with no handle and no document, which `create-account`
//! run again does not reuse: each try publishes another DID.
//!
//! The same order is in `move-in`'s second half: the handle is kept
//! (`keep_identity`) after the operation that names this server has gone
//! to the directory, and a handle taken here stops the move half way.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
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

type Sent = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

/// A PLC directory on this machine that keeps what it is sent and gives
/// each DID's operations back at `/<did>/log`, as in crates/cli/tests/cli.rs.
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

fn create(dir: &TempDir, handle: &str, url: &str) -> Output {
    solarpds(
        dir,
        &[
            "create-account",
            "s.db",
            "--handle",
            handle,
            "--hostname",
            "pds.example.com",
            "--plc",
            url,
        ],
    )
}

#[test]
fn a_handle_taken_here_is_found_out_after_the_did_is_published() {
    let dir = TempDir::new("review11-handle-taken");
    let (url, sent) = stand_in_directory();
    let first = create(&dir, "me.example.com", &url);
    assert!(first.status.success(), "{}", text(&first));
    let second = create(&dir, "me.example.com", &url);
    let third = create(&dir, "me.example.com", &url);
    let listed = text(&solarpds(&dir, &["accounts", "s.db"]));
    let published = sent.lock().unwrap().len();
    eprintln!(
        "second: {}\nthird: {}\naccounts:\n{listed}\noperations published: {published}",
        text(&second),
        text(&third)
    );
    assert!(!second.status.success() && !third.status.success());
    assert_eq!(
        published, 1,
        "a handle already taken here was refused only after each try had published a \
         new DID naming this server: {published} DIDs, and the store lists\n{listed}"
    );
}

#[test]
fn two_different_handles_make_two_accounts() {
    // The control.
    let dir = TempDir::new("review11-handle-taken-control");
    let (url, sent) = stand_in_directory();
    assert!(create(&dir, "me.example.com", &url).status.success());
    assert!(create(&dir, "you.example.com", &url).status.success());
    assert_eq!(sent.lock().unwrap().len(), 2);
}
