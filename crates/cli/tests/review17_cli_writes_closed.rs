//! Review of 7a68956: the command line's own writes do not look at the
//! power state. `solarpds write` commits while winding down, after the
//! checkpoint, and while waking, after `wake` has refused to open writes
//! because the clock is behind the newest commit: the very clock the wake
//! checklist keeps writes closed for. `import`, `move-in`, `move-out`,
//! `activate` and `deactivate` reach the store the same way.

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

const DID: &str = "did:plc:cccccccccccccccccccccccc";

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

fn store_with_account(dir: &TempDir, at: u64) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5c; 32]).unwrap();
    store.create_account(DID, &key, at).unwrap();
    std::fs::write(
        dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"hello","createdAt":"2026-12-01T00:00:00.000Z"}"#,
    )
    .unwrap();
}

fn records(dir: &TempDir) -> usize {
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .list_records(
            &account,
            "app.bsky.feed.post",
            None,
            false,
            100,
            |_, _, _| true,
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

fn write(dir: &TempDir, rkey: &str) -> Output {
    solarpds(
        dir,
        &[
            "write",
            "s.db",
            DID,
            "create",
            "app.bsky.feed.post",
            rkey,
            "post.json",
        ],
    )
}

#[test]
fn the_command_line_does_not_write_while_winding_down() {
    let dir = TempDir::new("review17-cli-winding");
    store_with_account(&dir, now_micros());
    let wound = solarpds(&dir, &["wind-down", "s.db"]);
    assert!(wound.status.success(), "{}", text(&wound));
    let written = write(&dir, "3kaaaaaaaaaa2");
    // Asleep once wind-down has finished (since the review of 72dbb28);
    // writes closed either way.
    assert_eq!(state(&dir), PowerState::Asleep);
    assert!(
        !written.status.success() && records(&dir) == 0,
        "written after wind-down said the power can go: {}",
        text(&written)
    );
}

#[test]
fn the_command_line_does_not_write_with_a_clock_wake_refused() {
    let dir = TempDir::new("review17-cli-waking");
    // The newest commit an hour from now: the clock is behind it.
    store_with_account(&dir, now_micros() + 3_600_000_000);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(!woken.status.success(), "{}", text(&woken));
    assert_eq!(state(&dir), PowerState::Waking);
    let written = write(&dir, "3kaaaaaaaaaa2");
    assert!(
        !written.status.success() && records(&dir) == 0,
        "written with the clock wake refused: {}",
        text(&written)
    );
}

/// The control: awake, the command line writes.
#[test]
fn control_the_command_line_writes_while_awake() {
    let dir = TempDir::new("review17-cli-awake");
    store_with_account(&dir, now_micros());
    let written = write(&dir, "3kaaaaaaaaaa2");
    assert!(written.status.success(), "{}", text(&written));
    assert_eq!(records(&dir), 1);
}
