//! Review of 57ac6fc: `wind-down` now closes writes, checkpoints, sets the
//! state asleep if it is still the winding down this run set, and then
//! checkpoints again to empty the log of that last write, before it says
//! "the power can go". `wake` opens writes from asleep, whatever boot set
//! it. Nothing looks at the state after asleep is set, so a `wake` that
//! comes while the second checkpoint is still trying (a reader holds part
//! of the log, and the tries go on for ten seconds) opens writes, and
//! `wind-down` then says the power can go with writes open. This is
//! finding 3 of the review of 72dbb28, moved from the first checkpoint to
//! the second.
//!
//! The window is the second checkpoint: milliseconds with nothing reading,
//! up to ten seconds with a reader. The test holds a reader from the moment
//! it sees asleep, which is inside that window when it is quick enough;
//! the whole run is tried again until it is.
//!
//! What is asked: `wind-down` does not say the power can go while writes
//! are open.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use rusqlite::OptionalExtension;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{PowerState, Store};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

const DID: &str = "did:plc:ssssssssssssssssssssssss";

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
/// open, as the server's is, so that the log is not emptied when another
/// connection closes.
fn store_with_account(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x73; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    store
        .set_power(PowerState::Awake, None, now_micros())
        .unwrap();
    store
}

fn start_wind_down(dir: &TempDir) -> Child {
    program()
        .current_dir(&dir.0)
        .args(["wind-down", "s.db"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// A reader on its own connection that looks at the state, a short read at
/// a time, and once it sees asleep stays in that read until told to stop.
/// Sends whether it saw asleep.
fn watch_for_asleep(
    dir: &TempDir,
    stop_looking: Arc<AtomicBool>,
) -> (
    mpsc::Receiver<bool>,
    mpsc::Sender<()>,
    std::thread::JoinHandle<()>,
) {
    let path = dir.file("s.db");
    let (seen, saw) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let reader = std::thread::spawn(move || {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.busy_timeout(Duration::from_secs(5)).unwrap();
        loop {
            conn.execute_batch("BEGIN").unwrap();
            let state: Option<String> = conn
                .query_row("SELECT state FROM power WHERE id = 1", [], |row| row.get(0))
                .optional()
                .unwrap();
            if state.as_deref() == Some("asleep") {
                seen.send(true).unwrap();
                let _ = released.recv_timeout(Duration::from_secs(60));
                conn.execute_batch("COMMIT").unwrap();
                return;
            }
            conn.execute_batch("COMMIT").unwrap();
            if stop_looking.load(Ordering::SeqCst) {
                seen.send(false).unwrap();
                return;
            }
        }
    });
    (saw, release, reader)
}

/// One run: wind-down with the reader watching. If the reader caught the
/// second checkpoint, `wake` is run while it waits; then the reader lets
/// go. Returns what wind-down and wake said and the state at the end, or
/// None if the reader came too late.
fn one_run(dir: &TempDir, with_wake: bool) -> Option<(Output, Option<Output>, PowerState)> {
    let owner = store_with_account(dir);
    let stop_looking = Arc::new(AtomicBool::new(false));
    let (saw, release, reader) = watch_for_asleep(dir, stop_looking.clone());
    let mut winding = start_wind_down(dir);
    // Until the reader has seen asleep, or wind-down has finished.
    let caught = loop {
        if let Ok(seen) = saw.recv_timeout(Duration::from_millis(5)) {
            break seen;
        }
        if winding.try_wait().unwrap().is_some() {
            stop_looking.store(true, Ordering::SeqCst);
            break saw.recv().unwrap();
        }
    };
    // Caught in time if wind-down is still trying to empty the log a
    // moment later.
    std::thread::sleep(Duration::from_millis(400));
    let still_trying = caught && winding.try_wait().unwrap().is_none();
    let woken = (still_trying && with_wake).then(|| solarpds(dir, &["wake", "s.db"]));
    let _ = release.send(());
    reader.join().unwrap();
    let wound = winding.wait_with_output().unwrap();
    let after = owner.power().unwrap().state;
    still_trying.then_some((wound, woken, after))
}

fn caught_run(name: &str, with_wake: bool) -> (Output, Option<Output>, PowerState) {
    for attempt in 0..30 {
        let dir = TempDir::new(&format!("{name}-{attempt}"));
        if let Some(found) = one_run(&dir, with_wake) {
            eprintln!("caught on run {}", attempt + 1);
            return found;
        }
    }
    panic!("the reader never caught wind-down's second checkpoint in 30 runs");
}

#[test]
fn wind_down_does_not_say_the_power_can_go_after_wake_opened_writes_from_asleep() {
    let (wound, woken, after) = caught_run("review19-wake-last-checkpoint", true);
    let woken = woken.unwrap();
    assert!(
        !(wound.status.success()
            && text(&wound).contains("the power can go")
            && after.writes_open()),
        "wind-down said the power can go, and writes are open ({}):\nwake: {}\nwind-down: {}",
        after.name(),
        text(&woken),
        text(&wound)
    );
}

/// The control: the same reader holding the second checkpoint, and no
/// wake: wind-down says the power can go once the reader lets go, asleep.
#[test]
fn control_with_no_wake_wind_down_ends_asleep() {
    let (wound, _, after) = caught_run("review19-wake-last-checkpoint-control", false);
    assert!(wound.status.success(), "{}", text(&wound));
    assert!(
        text(&wound).contains("the power can go"),
        "{}",
        text(&wound)
    );
    assert_eq!(after, PowerState::Asleep);
}
