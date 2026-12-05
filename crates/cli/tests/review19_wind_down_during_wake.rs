//! Review of 57ac6fc: `wake` now opens writes from asleep whenever it finds
//! it, where at 72dbb28 it opened from a winding down only if that was set
//! before `wake` began (`since < now`), so that a `wind-down` given while
//! `wake` ran stood. With asleep, a `wind-down` that begins while `wake` is
//! running and finishes before `wake`'s last step leaves asleep, and
//! `wake` opens writes over it, after `wind-down` has said the power can
//! go.
//!
//! The ordering comes about by itself. `wake` runs SQLite's quick check of
//! the whole file, a read that on a Pi Zero takes as long as reading the
//! store from its SD card, and that read keeps `wind-down`'s checkpoint
//! from finishing. When the quick check ends, `wake` asks for the write
//! lock to open writes, and `wind-down`'s checkpoint, if it is in one of
//! its tries, holds that lock: it finishes, sets asleep and checkpoints
//! again before `wake` gets in. If it is between tries, `wake` gets in
//! first, finds a winding down set in this boot, and refuses, as it
//! should. Here the quick check takes about 100 ms and ends inside
//! `wind-down`'s first try, and the first run goes wrong every time; with a
//! longer check the end lands anywhere in the tries' 300 ms round, so the
//! test runs it until one goes wrong, or twenty times.
//!
//! `wind-down` is started once `wake` has said its clock check passed, so
//! after `wake` has read the clock, and while its quick check runs (the
//! store is given 384 MiB of other pages for that). At 72dbb28, where
//! `wake` compared a winding down's time with its own, every run ends
//! closed (run against that commit's program: test-runs.txt).
//!
//! What is asked: a `wind-down` given while `wake` runs stands, as it did at
//! 72dbb28 and as review17_check_then_set asks of a winding down.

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
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:dddddddddddddddddddddddd";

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

fn start(dir: &Path, args: &[&str]) -> Child {
    program()
        .current_dir(dir)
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

/// A store with an account, waking, as `serve --waking` leaves it at boot,
/// and 384 MiB of other pages, so that the quick check `wake` runs takes a
/// moment here as it would on a board with a real store. The log emptied,
/// so that copies of the file are whole.
fn template(dir: &TempDir) -> Duration {
    let path = dir.file("template.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x64; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    store
        .set_power(PowerState::Waking, None, now_micros())
        .unwrap();
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE ballast (b BLOB);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 6144)
         INSERT INTO ballast SELECT randomblob(65536) FROM n;",
    )
    .unwrap();
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    let began = Instant::now();
    let found: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(found, "ok");
    began.elapsed()
}

/// One run on a fresh copy: `wake`, then `wind-down` once `wake` has
/// passed its clock check and begun its quick check. What each said, and
/// the state at the end.
fn one_run(dir: &TempDir, n: usize) -> (Output, Output, PowerState) {
    let run = dir.file(&format!("run{n}"));
    std::fs::create_dir_all(&run).unwrap();
    std::fs::copy(dir.file("template.db"), run.join("s.db")).unwrap();
    let mut waking = start(&run, &["wake", "s.db"]);
    let mut said = BufReader::new(waking.stdout.take().unwrap());
    let mut clock = String::new();
    said.read_line(&mut clock).unwrap();
    assert!(clock.starts_with("the clock is no earlier"), "{clock}");
    let winding = start(&run, &["wind-down", "s.db"]);
    let mut rest = String::new();
    said.read_to_string(&mut rest).unwrap();
    let mut woken = waking.wait_with_output().unwrap();
    woken.stdout = format!("{clock}{rest}").into_bytes();
    let wound = winding.wait_with_output().unwrap();
    let after = Store::open_existing(&run.join("s.db"))
        .unwrap()
        .power()
        .unwrap()
        .state;
    std::fs::remove_dir_all(&run).unwrap();
    (woken, wound, after)
}

fn power_went_with_writes_open(wound: &Output, after: PowerState) -> bool {
    wound.status.success() && text(wound).contains("the power can go") && after.writes_open()
}

#[test]
fn a_wind_down_given_while_wake_runs_stands() {
    let dir = TempDir::new("review19-wind-down-during-wake");
    let check = template(&dir);
    let mut outcomes = Vec::new();
    for n in 0..20 {
        let (woken, wound, after) = one_run(&dir, n);
        if power_went_with_writes_open(&wound, after) {
            panic!(
                "run {}: wind-down began while wake ran, said the power can go, and wake \
                 opened writes over it ({}); the quick check took {check:?}\nwake: {}\n\
                 wind-down: {}\nruns before: {outcomes:?}",
                n + 1,
                after.name(),
                text(&woken),
                text(&wound)
            );
        }
        outcomes.push((woken.status.success(), wound.status.success(), after.name()));
    }
}

/// The control: the same runs with no `wind-down`: `wake` opens writes
/// every time.
#[test]
fn control_with_no_wind_down_wake_opens() {
    let dir = TempDir::new("review19-wind-down-during-wake-control");
    template(&dir);
    for n in 0..3 {
        let run = dir.file(&format!("run{n}"));
        std::fs::create_dir_all(&run).unwrap();
        std::fs::copy(dir.file("template.db"), run.join("s.db")).unwrap();
        let woken = start(&run, &["wake", "s.db"]).wait_with_output().unwrap();
        assert!(woken.status.success(), "{}", text(&woken));
        let after = Store::open_existing(&run.join("s.db"))
            .unwrap()
            .power()
            .unwrap()
            .state;
        assert_eq!(after, PowerState::Awake);
    }
}
