//! Review of 7a68956: `serve --waking` closes writes every time the server
//! starts, "however the server last stopped". docs/power.md's supervisor
//! sketch starts the server that way at boot and runs `wake` once, when the
//! Pi has the time. A server started that way by a service manager is
//! started that way on every restart too: after a crash, an out-of-memory
//! kill or an upgrade in the afternoon it comes back with writes closed,
//! and nothing runs `wake` until the next boot.
//!
//! Within one boot the clock was trusted and the store checked when `wake`
//! passed, and SQLite recovers its own crash. What is asked here: a server
//! started with `--waking` after `wake` passed during this boot leaves
//! writes open, and one started on a store left awake from before this
//! boot (a battery that ran out) closes them. The time `wake` set is the
//! state's `since`, and the boot's time is in /proc/stat; a boot ID kept by
//! `wake` would do as well. A supervisor that runs `wake` after every start
//! of the server would make this test moot, and docs/power.md would need to
//! say so.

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

const DID: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";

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

fn store_with_account(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap();
    store.create_account(DID, &key, now_micros()).unwrap();
    store
}

/// Starts `serve --waking`, waits until it listens, and stops it.
fn restart_waking(dir: &TempDir) {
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
fn a_server_restarted_after_wake_this_boot_keeps_writes_open() {
    let dir = TempDir::new("review17-restart");
    drop(store_with_account(&dir));
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert_eq!(state(&dir), PowerState::Awake);
    // The server falls over and its service manager starts it again, the
    // same way it started it at boot.
    restart_waking(&dir);
    assert_eq!(
        state(&dir),
        PowerState::Awake,
        "a restart in the same boot closed writes, and nothing runs wake again until the next boot"
    );
}

/// The control: a store left saying awake from before this boot, as a
/// battery that ran out leaves it, is closed by `serve --waking`.
#[test]
fn control_a_store_left_awake_before_this_boot_is_closed() {
    let dir = TempDir::new("review17-restart-control");
    let store = store_with_account(&dir);
    // Set awake at the start of 1970, long before any boot, and in another
    // boot of the machine, as the kernel names them, which is what the
    // fix looks at.
    store.set_power(PowerState::Awake, None, 1).unwrap();
    drop(store);
    rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .execute("UPDATE power SET boot = 'an earlier boot'", [])
        .unwrap();
    restart_waking(&dir);
    assert_eq!(state(&dir), PowerState::Waking);
}
