//! Review of 72dbb28: `wake` now opens writes from waking, or from a
//! winding down whose `since` is earlier than when `wake` began, taken to
//! be "the winding down a halted box was left in". review17's test covers a
//! `wind-down` that comes after `wake` began. The other order is not
//! covered: a `wind-down` that set its state just before `wake` began and
//! is still checkpointing (a reader holds part of the log, and it tries
//! for ten seconds). `wake` opens writes over it, and `wind-down`, which
//! never looks at the state again, then says "the power can go" with
//! writes open. The supervisor cuts the power while the server takes
//! writes.
//!
//! The state carries the boot it was set in (`Power::set_this_boot`): a
//! winding down set in this boot is not one a halted box was left in.
//!
//! What is asked: `wind-down` does not say the power can go while writes
//! are open; either `wake` refuses, or `wind-down` notices.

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
use std::time::Duration;

const DID: &str = "did:plc:wwwwwwwwwwwwwwwwwwwwwwww";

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

/// A store with an account, awake, and the connection that made it kept
/// open, as the server's is, so that the log is not emptied when it closes.
fn store_with_account(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x77; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    store
        .set_power(PowerState::Awake, None, now_micros())
        .unwrap();
    store
}

/// A reader in the middle of a long read on its own connection, until told
/// to stop.
fn hold_a_reader(dir: &TempDir) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (held, hold) = mpsc::channel();
    let (done, finished) = mpsc::channel::<()>();
    let path = dir.file("s.db");
    let reader = std::thread::spawn(move || {
        let reader = Store::open_existing(&path).unwrap();
        reader
            .snapshot(|s| -> Result<(), solarpds_store::Error> {
                s.account(DID)?;
                held.send(()).unwrap();
                let _ = finished.recv_timeout(Duration::from_secs(60));
                Ok(())
            })
            .unwrap();
    });
    hold.recv().unwrap();
    (done, reader)
}

fn wind_down(dir: &TempDir) -> std::thread::JoinHandle<Output> {
    let at = dir.0.clone();
    std::thread::spawn(move || {
        program()
            .current_dir(at)
            .args(["wind-down", "s.db"])
            .output()
            .unwrap()
    })
}

#[test]
fn wind_down_does_not_say_the_power_can_go_after_wake_opened_writes() {
    let dir = TempDir::new("review18-wake-during-wind-down");
    let owner = store_with_account(&dir);
    let (done, reader) = hold_a_reader(&dir);
    let winding = wind_down(&dir);
    // wind-down has closed writes and is trying to checkpoint.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(owner.power().unwrap().state, PowerState::WindingDown);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    // The reader finishes; wind-down's next try empties the log.
    done.send(()).unwrap();
    reader.join().unwrap();
    let wound = winding.join().unwrap();
    let after = owner.power().unwrap().state;
    assert!(
        !(wound.status.success() && after.writes_open()),
        "wind-down said the power can go, and writes are open ({}):\nwake: {}\nwind-down: {}",
        after.name(),
        text(&woken),
        text(&wound)
    );
}

/// The control: the same reader and wind-down, and no wake: wind-down says
/// the power can go once the reader is done, with writes closed.
#[test]
fn control_with_no_wake_wind_down_ends_closed() {
    let dir = TempDir::new("review18-wake-during-wind-down-control");
    let owner = store_with_account(&dir);
    let (done, reader) = hold_a_reader(&dir);
    let winding = wind_down(&dir);
    std::thread::sleep(Duration::from_millis(1500));
    done.send(()).unwrap();
    reader.join().unwrap();
    let wound = winding.join().unwrap();
    assert!(wound.status.success(), "{}", text(&wound));
    assert!(text(&wound).contains("the power can go"));
    // Asleep once wind-down has finished, since the fix: closed either way.
    assert_eq!(owner.power().unwrap().state, PowerState::Asleep);
}
