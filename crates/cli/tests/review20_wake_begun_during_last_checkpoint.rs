//! Review of 18c0c55: `wind-down` now looks at the state again after its
//! second checkpoint and fails unless it is still the asleep it set, and
//! `wake` opens from asleep only if it read that same asleep (by `since`)
//! as it began. Together these catch a `wake` that runs during the second
//! checkpoint only if `wake` also finishes before the checkpoint does.
//!
//! A `wake` that begins while the second checkpoint is still trying (a
//! reader holds part of the log, as an export or a relay reading the
//! firehose does) reads asleep as it begins, so the new `before` rule lets
//! it open from that asleep. Its quick check then reads the whole file,
//! which on a board takes as long as reading the store off the SD card.
//! If the reader lets go meanwhile, the checkpoint finishes, `wind-down`
//! looks, still finds the asleep it set, and says the power can go; then
//! `wake` finishes its quick check and opens writes.
//!
//! The test holds a reader from the moment it sees asleep (as
//! review19_wake_during_last_checkpoint does), starts `wake` while the
//! second checkpoint is still trying, and lets the reader go once `wake`
//! has said its clock check passed, so while its quick check runs. For the
//! test to fail at 18c0c55 the quick check must outlast the checkpoint's
//! next try (a fifth of a second at most); on the reviewer's machine that
//! took a store with 2 GiB of other pages (`SOLARPDS_TEST_BALLAST_MIB=2048`).
//! On a Pi Zero reading from an SD card a much smaller store likely would,
//! though only a board can tell how small. With the lock that fixed it,
//! `wake` stands back whatever the size, so the store has 256 MiB by
//! default: 2 GiB in each of the two tests, with the log as large again
//! while it was written, filled CI's disk. The control is the same with the
//! reader let go only after `wake` has finished, which is the case 18c0c55
//! does catch.
//!
//! What is asked: `wind-down` does not say the power can go if a `wake`
//! that began before its last look opens writes after it.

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
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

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

fn start(dir: &TempDir, args: &[&str]) -> Child {
    program()
        .current_dir(&dir.0)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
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

/// A store with an account and 256 MiB of other pages, or as many as
/// `SOLARPDS_TEST_BALLAST_MIB` says, the log emptied. Written 64 MiB at a
/// time, so that the log never holds more than that. Returns how long a
/// quick check of it takes here.
fn big_store(dir: &TempDir) -> Duration {
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x77; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    drop(store);
    let mib: u64 = std::env::var("SOLARPDS_TEST_BALLAST_MIB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(256);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE ballast (b BLOB);")
        .unwrap();
    for _ in 0..mib.div_ceil(64) {
        conn.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1024)
             INSERT INTO ballast SELECT zeroblob(65536) FROM n;",
        )
        .unwrap();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    }
    let began = Instant::now();
    let found: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(found, "ok");
    began.elapsed()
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

struct Run {
    wound: Output,
    woken: Output,
    after: PowerState,
}

/// One run on the store, set awake first by `owner`, a connection kept
/// open as the server's is. `wind-down` with the reader watching; once the
/// reader has caught the second checkpoint, `wake` is started, and the
/// reader lets go when `wake` has said its clock line if `early`, or once
/// `wake` has finished if not. None if the reader came too late.
fn one_run(dir: &TempDir, owner: &Store, early: bool) -> Option<Run> {
    owner
        .set_power(PowerState::Awake, None, now_micros())
        .unwrap();
    owner.checkpoint().unwrap();
    let stop_looking = Arc::new(AtomicBool::new(false));
    let (saw, release, reader) = watch_for_asleep(dir, stop_looking.clone());
    let mut winding = start(dir, &["wind-down", "s.db"]);
    let caught = loop {
        if let Ok(seen) = saw.recv_timeout(Duration::from_millis(5)) {
            break seen;
        }
        if winding.try_wait().unwrap().is_some() {
            stop_looking.store(true, Ordering::SeqCst);
            break saw.recv().unwrap();
        }
    };
    std::thread::sleep(Duration::from_millis(400));
    if !(caught && winding.try_wait().unwrap().is_none()) {
        let _ = release.send(());
        reader.join().unwrap();
        winding.wait().unwrap();
        return None;
    }
    let mut waking = start(dir, &["wake", "s.db"]);
    let mut said = BufReader::new(waking.stdout.take().unwrap());
    let mut clock = String::new();
    said.read_line(&mut clock).unwrap();
    assert!(clock.starts_with("the clock is no earlier"), "{clock}");
    if early {
        let _ = release.send(());
    }
    let mut rest = String::new();
    said.read_to_string(&mut rest).unwrap();
    let mut woken = waking.wait_with_output().unwrap();
    woken.stdout = format!("{clock}{rest}").into_bytes();
    if !early {
        let _ = release.send(());
    }
    reader.join().unwrap();
    let wound = winding.wait_with_output().unwrap();
    let after = owner.power().unwrap().state;
    Some(Run {
        wound,
        woken,
        after,
    })
}

fn said_the_power_can_go(run: &Run) -> bool {
    run.wound.status.success() && text(&run.wound).contains("the power can go")
}

#[test]
fn a_wake_begun_during_the_last_checkpoint_does_not_open_after_the_power_can_go() {
    let dir = TempDir::new("review20-wake-begun-last-checkpoint");
    let check = big_store(&dir);
    let owner = Store::open_existing(&dir.file("s.db")).unwrap();
    let mut outcomes = Vec::new();
    for attempt in 0..10 {
        let Some(run) = one_run(&dir, &owner, true) else {
            outcomes.push("reader too late".to_owned());
            continue;
        };
        assert!(
            !(said_the_power_can_go(&run) && run.after.writes_open()),
            "run {}: wake began during wind-down's last checkpoint; wind-down said the power \
             can go, and wake then opened writes ({}); the quick check takes {check:?} here\n\
             wake: {}\nwind-down: {}\nruns before: {outcomes:?}",
            attempt + 1,
            run.after.name(),
            text(&run.woken),
            text(&run.wound)
        );
        if said_the_power_can_go(&run) && run.after == PowerState::Asleep {
            // wake stood back, as asked.
            return;
        }
        // wake finished first, and wind-down saw it: the case 18c0c55
        // catches. Tried again.
        outcomes.push(format!(
            "wake {}, wind-down {}, {}",
            run.woken.status.success(),
            run.wound.status.success(),
            run.after.name()
        ));
    }
    panic!("wake never began and finished as wanted in ten runs: {outcomes:?}");
}

/// The control: the same, but the reader lets go only once `wake` has
/// finished, so that `wake` is done while the checkpoint still tries. At
/// 18c0c55 `wake` opens writes and `wind-down` sees it and does not say the
/// power can go; with a fix that has `wake` stand back, `wind-down` says it
/// with writes closed. Either way, not both.
#[test]
fn control_wake_finished_before_the_checkpoint() {
    let dir = TempDir::new("review20-wake-begun-last-checkpoint-control");
    big_store(&dir);
    let owner = Store::open_existing(&dir.file("s.db")).unwrap();
    for _ in 0..10 {
        let Some(run) = one_run(&dir, &owner, false) else {
            continue;
        };
        eprintln!(
            "wake: {}\nwind-down: {}\nafter: {}",
            text(&run.woken),
            text(&run.wound),
            run.after.name()
        );
        assert!(
            !(said_the_power_can_go(&run) && run.after.writes_open()),
            "wake: {}\nwind-down: {}",
            text(&run.woken),
            text(&run.wound)
        );
        return;
    }
    panic!("the reader never caught the second checkpoint in ten runs");
}
