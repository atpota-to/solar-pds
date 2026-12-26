//! Review of 7a68956: `solarpds power awake|thrifty` reads the state, and
//! sets the new one in a separate statement; `solarpds wake` sets awake at
//! its end without looking again. A `wind-down` that lands between the two
//! is overwritten, and writes are open again after wind-down has said the
//! power can go.
//!
//! The window is made wide and certain here the way the server or an import
//! makes it: another connection holds the write lock, so the command's set
//! waits (up to SQLite's five-second busy timeout) after it has looked. The
//! holder then writes what wind-down writes and lets go.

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
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

const DID: &str = "did:plc:tttttttttttttttttttttttt";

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

fn store_with_account(dir: &TempDir, state: PowerState) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5d; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    store.set_power(state, None, now_micros()).unwrap();
}

fn state(dir: &TempDir) -> PowerState {
    Store::open_existing(&dir.file("s.db"))
        .unwrap()
        .power()
        .unwrap()
        .state
}

/// Takes the write lock (a fresh hour for the uploads, in a transaction left open),
/// holds it for `held`, then writes what `solarpds wind-down` writes and
/// commits. Returns once the lock is held.
fn hold_then_wind_down(path: PathBuf, held: Duration, wind: bool) -> JoinHandle<()> {
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let holder = Store::open_existing(&path).unwrap();
        holder
            .snapshot(|s| -> Result<(), solarpds_store::Error> {
                s.renew_unused_uploads(now_micros())?;
                tx.send(()).unwrap();
                std::thread::sleep(held);
                if wind {
                    s.set_power(PowerState::WindingDown, Some(600), now_micros())?;
                }
                Ok(())
            })
            .unwrap();
    });
    rx.recv().unwrap();
    handle
}

#[test]
fn power_thrifty_does_not_reopen_writes_wind_down_closed() {
    let dir = TempDir::new("review17-race-power");
    store_with_account(&dir, PowerState::Awake);
    let holder = hold_then_wind_down(dir.file("s.db"), Duration::from_millis(1500), true);
    // The supervisor's quarter-hourly reading, at the same moment as the
    // wind-down: it finds writes open, and waits for the lock to set thrifty.
    let set = solarpds(&dir, &["power", "s.db", "thrifty"]);
    holder.join().unwrap();
    assert_eq!(
        state(&dir),
        PowerState::WindingDown,
        "power set thrifty over a wind-down: {}",
        text(&set)
    );
}

#[test]
fn wake_does_not_reopen_writes_wind_down_closed() {
    let dir = TempDir::new("review17-race-wake");
    store_with_account(&dir, PowerState::Waking);
    let holder = hold_then_wind_down(dir.file("s.db"), Duration::from_millis(1500), true);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    holder.join().unwrap();
    assert_eq!(
        state(&dir),
        PowerState::WindingDown,
        "wake opened writes over a wind-down: {}",
        text(&woken)
    );
}

/// The control: the same lock held, and no wind-down: `power thrifty` and
/// `wake` wait their turn and do what they are asked.
#[test]
fn control_with_no_wind_down_both_wait_and_set() {
    let dir = TempDir::new("review17-race-control");
    store_with_account(&dir, PowerState::Awake);
    let holder = hold_then_wind_down(dir.file("s.db"), Duration::from_millis(1500), false);
    let set = solarpds(&dir, &["power", "s.db", "thrifty"]);
    holder.join().unwrap();
    assert!(set.status.success(), "{}", text(&set));
    assert_eq!(state(&dir), PowerState::Thrifty);

    let dir = TempDir::new("review17-race-control-wake");
    store_with_account(&dir, PowerState::Waking);
    let holder = hold_then_wind_down(dir.file("s.db"), Duration::from_millis(1500), false);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    holder.join().unwrap();
    assert!(woken.status.success(), "{}", text(&woken));
    assert_eq!(state(&dir), PowerState::Awake);
}
