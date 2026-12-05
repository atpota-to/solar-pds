//! Review of 7a68956: the wake checklist's clock check compares the clock
//! with the newest commit's revision only. The store holds later times than
//! that: events that are not commits (an account activated or deactivated,
//! a handle changed) are stamped with the clock when they happened and
//! leave every revision as it was. A clock behind them passes the check,
//! and the next event the server makes is stamped earlier than the one
//! before it, by more than the five minutes `append_event` carries over.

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

const DID: &str = "did:plc:kkkkkkkkkkkkkkkkkkkkkkkk";
const HOUR: u64 = 3_600_000_000;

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

fn state(dir: &TempDir) -> PowerState {
    Store::open_existing(&dir.file("s.db"))
        .unwrap()
        .power()
        .unwrap()
        .state
}

fn store(dir: &TempDir) -> Store {
    Store::open(&dir.file("s.db")).unwrap()
}

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x5f; 32]).unwrap()
}

#[test]
fn a_clock_behind_the_newest_event_keeps_writes_closed() {
    let dir = TempDir::new("review17-clock-events");
    let now = now_micros();
    {
        let store = store(&dir);
        // The last commit two hours ago; the account deactivated and
        // activated again an hour from now, by the clock of that time.
        // Now the clock is an hour behind what the store has seen.
        store.create_account(DID, &key(), now - 2 * HOUR).unwrap();
        store.deactivate(DID, now + HOUR).unwrap();
        store.activate(DID, now + HOUR).unwrap();
        let rev = store.account(DID).unwrap().unwrap().rev;
        assert!(
            rev.timestamp_micros() < now,
            "no commit is ahead of the clock"
        );
    }
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert_eq!(
        state(&dir),
        PowerState::Waking,
        "writes opened with the clock an hour behind the newest event: {}",
        text(&woken)
    );
}

/// The control: the same hour, in a commit, is caught.
#[test]
fn control_a_clock_behind_the_newest_commit_is_caught() {
    let dir = TempDir::new("review17-clock-commit");
    store(&dir)
        .create_account(DID, &key(), now_micros() + HOUR)
        .unwrap();
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(!woken.status.success(), "{}", text(&woken));
    assert_eq!(state(&dir), PowerState::Waking);
}
