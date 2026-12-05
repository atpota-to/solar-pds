//! Review of 7a68956: a blob taken in for a post that has not been written
//! yet is kept for an hour (`KEEP_UNUSED_MICROS`), and removed at the next
//! opening of the store after that. Power states make that hour run while
//! the record cannot be written: an image uploaded, then wind-down, and the
//! post refused with `Retry-After` (an hour by default, exactly the time
//! the blob is kept). The next morning `serve --waking` and `wake` open
//! the store, with the clock the checklist has not yet trusted, and the
//! blob is gone; a client that comes back as told, with the blob it was
//! given, is refused with BlobNotFound. The supervisor's quarter-hourly
//! `power --battery` opens the store too, and clears it even before the
//! sleep.
//!
//! What is asked: a blob taken in before writes closed is still there just
//! after `wake` opens them.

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
use std::path::PathBuf;
use std::process::{Command, Output};

const DID: &str = "did:plc:iiiiiiiiiiiiiiiiiiiiiiii";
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

/// A store with an account and an image taken in `ago` microseconds ago,
/// for a post not yet written; `then` sets the power state after it. The
/// image's file: looked at on disk, since opening the store would clear
/// it.
fn store_with_upload(dir: &TempDir, ago: u64, then: Option<PowerState>) -> PathBuf {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x62; 32]).unwrap();
    let at = now_micros() - ago;
    store.create_account(DID, &key, at - 1_000_000).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let image = vec![0x89u8; 2048];
    let added = store
        .upload_blob(&account, &mut image.as_slice(), "image/png", at)
        .unwrap();
    let (BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) = added;
    if let Some(state) = then {
        // Wind-down half a minute after the upload, before the post; then
        // the box slept, and this is another boot of it, as the kernel
        // names them.
        store.set_power(state, Some(3600), at + 30_000_000).unwrap();
        rusqlite::Connection::open(dir.file("s.db"))
            .unwrap()
            .execute("UPDATE power SET boot = 'last night'", [])
            .unwrap();
    }
    let file = dir.file("s.db.blobs").join(DID).join(info.cid.to_string());
    assert!(file.exists(), "{}", file.display());
    file
}

#[test]
fn an_image_taken_in_before_winding_down_outlasts_the_night() {
    let dir = TempDir::new("review17-blob-night");
    // Uploaded ten hours ago, then wind-down; the box slept the night.
    let file = store_with_upload(&dir, 10 * HOUR, Some(PowerState::WindingDown));
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert!(
        file.exists(),
        "the image for a post refused while winding down was removed when the box woke"
    );
}

/// The control: an image no post took up in two hours, with writes open
/// all along, is removed, as designed.
#[test]
fn control_an_image_unused_while_awake_is_removed() {
    let dir = TempDir::new("review17-blob-awake");
    let file = store_with_upload(&dir, 2 * HOUR, None);
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert!(!file.exists());
}
