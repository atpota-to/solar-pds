//! Review of 72dbb28: `serve --waking` leaves writes open when the state
//! says they are open and was set in this boot of the machine
//! (`Power::set_this_boot`). But every `set_power` stamps the boot it runs
//! in, and `solarpds power awake|thrifty` moves between the two open
//! states with it. So a store left saying awake by a battery that ran out
//! in the last boot is stamped with this boot by the supervisor's
//! quarter-hourly `power ... thrifty --battery N`, if that runs before the
//! server starts (a timer that fires at boot for the run it missed, or a
//! server that failed to start the first time and is started again
//! later). `serve --waking` then takes the stale "awake" for one `wake`
//! opened in this boot, and writes are open with no clock check and no
//! quick check: the case the flag exists for.
//!
//! What is asked: writes opened in an earlier boot stay a reason to close
//! them on `serve --waking`, whatever `power` has done since between the
//! two open states.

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
use std::io::{BufRead, BufReader};
use std::process::{Command, Output, Stdio};

const DID: &str = "did:plc:pppppppppppppppppppppppp";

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

/// A store with an account, left saying awake by an earlier boot of the
/// machine: `wake` opened writes then, and the battery ran out without a
/// wind-down.
fn store_left_awake_by_an_earlier_boot(dir: &TempDir) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x71; 32]).unwrap();
    let now = now_micros();
    store
        .create_account(DID, &key, now - 3_600_000_000)
        .unwrap();
    store
        .set_power(PowerState::Awake, None, now - 3_000_000_000)
        .unwrap();
    drop(store);
    rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .execute("UPDATE power SET boot = 'an earlier boot'", [])
        .unwrap();
}

/// Starts `serve --waking`, waits until it listens, and stops it.
fn start_waking(dir: &TempDir) {
    let mut server = program()
        .current_dir(&dir.0)
        .args([
            "serve",
            "s.db",
            "--hostname",
            "pds.test",
            "--listen",
            "127.0.0.1:0",
            "--waking",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.starts_with("listening on "), "{line}");
    server.kill().unwrap();
    let _ = server.wait();
}

#[test]
fn a_battery_reading_before_the_server_starts_does_not_skip_the_wake_checklist() {
    let dir = TempDir::new("review18-power-marks-boot");
    store_left_awake_by_an_earlier_boot(&dir);
    // The supervisor's quarter-hourly reading, in this boot, before the
    // server is up: below 35%, so thrifty. Writes are open, so it is let.
    let reading = solarpds(&dir, &["power", "s.db", "thrifty", "--battery", "30"]);
    assert!(reading.status.success(), "{}", text(&reading));
    start_waking(&dir);
    let after = state(&dir);
    assert!(
        !after.writes_open(),
        "serve --waking left writes open ({}) on a store left awake by an earlier boot, \
         because `power thrifty` had stamped this boot on it: no wake checklist ran",
        after.name()
    );
}

/// The control: with no reading in between, the same store is closed by
/// `serve --waking`, as review17's control has it.
#[test]
fn control_with_no_reading_serve_waking_closes_writes() {
    let dir = TempDir::new("review18-power-marks-boot-control");
    store_left_awake_by_an_earlier_boot(&dir);
    // A reading with no state keeps the state, and its boot.
    let reading = solarpds(&dir, &["power", "s.db", "--battery", "30"]);
    assert!(reading.status.success(), "{}", text(&reading));
    start_waking(&dir);
    assert_eq!(state(&dir), PowerState::Waking);
}
