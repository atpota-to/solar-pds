//! Review of 72dbb28: `wake --trust-clock` is the way out for a store whose
//! newest time ran ahead of the true one. But `wake` opens from winding
//! down only when the wind-down's `since` is earlier than its own clock
//! (`p.since_micros < now`), and `--trust-clock` does not reach that test.
//! A box whose clock ran ahead the day before stamped its commits and its
//! wind-down ahead; with the true clock this boot, `wake --trust-clock`
//! passes the clock check and then refuses, saying "the state changed to
//! winding-down while waking", which it did not, and nothing opens writes
//! until the clock passes the wind-down's time. The same happens to a
//! plain `wake` with any clock between the newest commit and the
//! wind-down's time.
//!
//! This is the path where `wake` meets the state the last halt left: the
//! server started after `wake`, or without `--waking`. `serve --waking`
//! first sets waking, and the test does not apply (the control).
//!
//! The state carries the boot it was set in: a winding down from an
//! earlier boot is one a halted box was left in, whatever its time says.
//!
//! What is asked: `wake --trust-clock` opens writes from a winding down
//! left by an earlier boot.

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
const DAY: u64 = 24 * 3_600_000_000;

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

/// A store whose last boot had a clock a day ahead: its account's commit
/// and then a wind-down, both stamped by that clock, and the state left
/// as `state`, in that boot.
fn store_from_a_clock_a_day_ahead(dir: &TempDir, state: PowerState) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x7b; 32]).unwrap();
    let ahead = now_micros() + DAY;
    store.create_account(DID, &key, ahead).unwrap();
    store
        .set_power(state, Some(3600), ahead + 60_000_000)
        .unwrap();
    drop(store);
    rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .execute("UPDATE power SET boot = 'an earlier boot'", [])
        .unwrap();
}

#[test]
fn wake_trust_clock_opens_from_the_winding_down_the_last_halt_left() {
    let dir = TempDir::new("review18-trust-clock-winding-down");
    store_from_a_clock_a_day_ahead(&dir, PowerState::WindingDown);
    let woken = solarpds(&dir, &["wake", "s.db", "--trust-clock"]);
    assert!(
        woken.status.success() && state(&dir) == PowerState::Awake,
        "wake --trust-clock left writes closed ({}) on a store a halted box left winding \
         down: {}",
        state(&dir).name(),
        text(&woken)
    );
}

/// The control: the same store, as `serve --waking` leaves it (waking),
/// is opened by `wake --trust-clock`; and plain `wake` keeps writes closed
/// on the clock check, as designed.
#[test]
fn control_from_waking_trust_clock_opens() {
    let dir = TempDir::new("review18-trust-clock-waking");
    store_from_a_clock_a_day_ahead(&dir, PowerState::Waking);
    let plain = solarpds(&dir, &["wake", "s.db"]);
    assert!(!plain.status.success(), "{}", text(&plain));
    assert!(
        text(&plain).contains("earlier than the newest"),
        "{}",
        text(&plain)
    );
    let woken = solarpds(&dir, &["wake", "s.db", "--trust-clock"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert_eq!(state(&dir), PowerState::Awake);
}
