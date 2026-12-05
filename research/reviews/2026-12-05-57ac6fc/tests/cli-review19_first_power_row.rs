//! Review of 57ac6fc: for awake and thrifty, the `boot` column now means
//! "the boot `wake` opened writes in", kept when `power` moves between the
//! two (`set_power`'s upsert). Two ways of making the first row of the
//! power table, on a store never told, do not say that:
//!
//! - `power <store> thrifty` (or `awake`) with no `--battery` inserts the
//!   row with this boot, as if `wake` had opened writes in it. `serve
//!   --waking` then leaves writes open with no wake checklist. With
//!   `--battery`, `set_battery` inserts the row first with no boot, and
//!   `serve --waking` closes writes. Which of the two a supervisor's
//!   script does decides whether the checklist runs. A store is never told
//!   until the supervisor's first command: the first boot after the power
//!   states are installed on a box that ran without them, after whatever
//!   stop that box last had.
//! - a row with no boot (`power --battery` on a store never told, kept
//!   through `power thrifty|awake` since 57ac6fc) is taken by `serve
//!   --waking` as one from an earlier boot, and writes close; but the
//!   clearing at opening (`clear_unused_at_opening`, `boot IS NOT NULL AND
//!   boot IS NOT ?3`) takes it as this boot's, and removes uploads waiting
//!   for their post on the clock the checklist has not yet trusted:
//!   finding 5 of the review of 72dbb28, on a store whose readings began
//!   before any `wind-down`, `wake` or `serve --waking`.
//!
//! What is asked: a row `wake` has not stamped is one from an earlier boot
//! for both: `serve --waking` closes writes, and opening the store clears
//! nothing.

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
use solarpds_store::{BlobAdded, PowerState, Store};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const DID: &str = "did:plc:ffffffffffffffffffffffff";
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

fn boot_column(dir: &TempDir) -> Option<String> {
    rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .query_row("SELECT boot FROM power WHERE id = 1", [], |row| row.get(0))
        .unwrap()
}

/// A store with an account and no power row: never told, as a box that
/// ran without a supervisor leaves it, or one whose store came from before
/// the power states.
fn store_never_told(dir: &TempDir) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x66; 32]).unwrap();
    store
        .create_account(DID, &key, now_micros() - 20 * HOUR)
        .unwrap();
}

/// Starts `serve --waking`, as at boot, waits until it listens, and stops
/// it.
fn boot(dir: &TempDir) {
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
fn a_state_set_on_a_store_never_told_does_not_skip_the_wake_checklist() {
    let dir = TempDir::new("review19-first-row-state");
    store_never_told(&dir);
    // The supervisor's first command, in this boot, before the server is
    // up: the state alone.
    let set = solarpds(&dir, &["power", "s.db", "thrifty"]);
    assert!(set.status.success(), "{}", text(&set));
    let stamped = boot_column(&dir);
    boot(&dir);
    let after = state(&dir);
    assert!(
        !after.writes_open(),
        "serve --waking left writes open ({}) on a store `wake` never opened, because `power \
         thrifty` made its first row with this boot ({stamped:?}): no wake checklist ran",
        after.name()
    );
}

/// The control: the same with the battery's reading in the same command.
/// The row is made by the reading, with no boot, and `serve --waking`
/// closes writes.
#[test]
fn control_with_a_reading_serve_waking_closes_writes() {
    let dir = TempDir::new("review19-first-row-state-control");
    store_never_told(&dir);
    let set = solarpds(&dir, &["power", "s.db", "thrifty", "--battery", "30"]);
    assert!(set.status.success(), "{}", text(&set));
    assert_eq!(boot_column(&dir), None);
    boot(&dir);
    assert_eq!(state(&dir), PowerState::Waking);
}

/// The supervisor's readings began before any wind-down, wake or `serve
/// --waking` (`power thrifty --battery 30`), an image was taken in ten
/// hours ago for a post not yet written, and the battery ran out. The
/// image's file, looked at on disk.
fn store_read_then_left(dir: &TempDir, boot: Option<&str>) -> PathBuf {
    store_never_told(dir);
    let reading = solarpds(dir, &["power", "s.db", "thrifty", "--battery", "30"]);
    assert!(reading.status.success(), "{}", text(&reading));
    assert_eq!(boot_column(dir), None);
    if let Some(boot) = boot {
        rusqlite::Connection::open(dir.file("s.db"))
            .unwrap()
            .execute("UPDATE power SET boot = ?1", [boot])
            .unwrap();
    }
    let store = Store::open(&dir.file("s.db")).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let image = vec![0x89u8; 2048];
    let added = store
        .upload_blob(
            &account,
            &mut image.as_slice(),
            "image/png",
            now_micros() - 10 * HOUR,
        )
        .unwrap();
    let (BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) = added;
    let file = dir.file("s.db.blobs").join(DID).join(info.cid.to_string());
    assert!(file.exists(), "{}", file.display());
    file
}

#[test]
fn a_row_with_no_boot_keeps_the_waiting_uploads_at_boot() {
    let dir = TempDir::new("review19-first-row-upload");
    let file = store_read_then_left(&dir, None);
    boot(&dir);
    let closed = state(&dir);
    assert!(
        file.exists(),
        "an image for a post was removed when the box booted, before the wake checklist \
         trusted the clock; serve --waking took the same row as an earlier boot's and \
         closed writes ({})",
        closed.name()
    );
}

/// The control: the same row with an earlier boot in it keeps the image.
#[test]
fn control_a_row_from_an_earlier_boot_keeps_the_waiting_uploads() {
    let dir = TempDir::new("review19-first-row-upload-control");
    let file = store_read_then_left(&dir, Some("an earlier boot"));
    boot(&dir);
    assert_eq!(state(&dir), PowerState::Waking);
    assert!(file.exists());
}
