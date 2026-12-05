//! Review of 7a68956: docs/power.md says `wind-down` asks again "for up to
//! ten seconds while a reader, such as an export, keeps part of the log in
//! use". Each `PRAGMA wal_checkpoint(TRUNCATE)` already waits SQLite's busy
//! timeout, five seconds, for the reader before it says busy, and the loop
//! asks eleven times with a second between: about a minute in all.
//!
//! A reader that holds its snapshot (here a read transaction kept open by
//! another connection) keeps the log from being emptied; wind-down should
//! give up in about the time it says.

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
use solarpds_store::{PowerState, Store};
use std::process::{Command, Output};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:gggggggggggggggggggggggg";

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

/// A store with an account, and the connection that made it kept open, as
/// the server's is, so that the log is not emptied when it closes.
fn store_with_account(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5e; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    store
}

fn wind_down(dir: &TempDir) -> (Output, Duration) {
    let began = Instant::now();
    let out = program()
        .current_dir(&dir.0)
        .args(["wind-down", "s.db"])
        .output()
        .unwrap();
    (out, began.elapsed())
}

#[test]
fn wind_down_gives_up_on_a_reader_in_about_ten_seconds() {
    let dir = TempDir::new("review17-gives-up");
    let owner = store_with_account(&dir);
    // A reader in the middle of a long read, as a quick check or a slow
    // export piece is: a read transaction left open on its own connection.
    let (held, hold) = mpsc::channel();
    let (done, finished) = mpsc::channel::<()>();
    let path = dir.file("s.db");
    let reader = std::thread::spawn(move || {
        let reader = Store::open_existing(&path).unwrap();
        reader
            .snapshot(|s| -> Result<(), solarpds_store::Error> {
                s.account(DID)?;
                held.send(()).unwrap();
                let _ = finished.recv_timeout(Duration::from_secs(150));
                Ok(())
            })
            .unwrap();
    });
    hold.recv().unwrap();
    let (out, took) = wind_down(&dir);
    done.send(()).unwrap();
    reader.join().unwrap();
    // It gives up, with writes closed.
    assert!(!out.status.success(), "{}", text(&out));
    assert_eq!(owner.power().unwrap().state, PowerState::WindingDown);
    assert!(
        took < Duration::from_secs(20),
        "wind-down took {took:?} to give up, where the docs say about ten seconds: {}",
        text(&out)
    );
}

/// The control: with no reader, wind-down empties the log at once.
#[test]
fn control_with_no_reader_wind_down_is_quick() {
    let dir = TempDir::new("review17-gives-up-control");
    let _owner = store_with_account(&dir);
    let (out, took) = wind_down(&dir);
    assert!(out.status.success(), "{}", text(&out));
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(
        std::fs::metadata(dir.file("s.db-wal")).map_or(0, |m| m.len()),
        0
    );
}
