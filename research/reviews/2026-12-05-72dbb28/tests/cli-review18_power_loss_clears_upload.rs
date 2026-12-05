//! Review of 72dbb28 (with c56aafa, which moves the check into
//! `clear_unused_blobs`'s own query): unused uploads are not cleared while
//! writes are closed, and `wake` gives them a fresh hour. That covers a box
//! that wound down. A box whose battery ran out without a wind-down (the
//! case `serve --waking` exists for) leaves the store saying awake, and
//! `serve --waking` opens the store, which clears unused uploads, before it
//! sets waking. So an image taken in just before the power went is removed
//! at boot, with the clock the wake checklist has not yet trusted (a clock
//! far ahead at boot removes every unused upload), and `wake` has nothing
//! left to renew. A client that posts again with the blob it was given
//! gets BlobNotFound: finding 8 of the review of 7a68956 by another road.
//!
//! What is asked: `serve --waking` on a store left awake by an earlier
//! boot keeps the uploads waiting for their post until `wake` has run.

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

const DID: &str = "did:plc:uuuuuuuuuuuuuuuuuuuuuuuu";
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

/// A store with an account and an image taken in ten hours ago for a post
/// not yet written, left in `state` by an earlier boot of the machine. The
/// image's file, looked at on disk, since opening the store would clear it.
fn store_left_by_an_earlier_boot(dir: &TempDir, state: PowerState) -> PathBuf {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x75; 32]).unwrap();
    let at = now_micros() - 10 * HOUR;
    store.create_account(DID, &key, at - 1_000_000).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let image = vec![0x89u8; 2048];
    let added = store
        .upload_blob(&account, &mut image.as_slice(), "image/png", at)
        .unwrap();
    let (BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) = added;
    // The power went half a minute later: with a wind-down, or without.
    store.set_power(state, None, at + 30_000_000).unwrap();
    drop(store);
    rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .execute("UPDATE power SET boot = 'an earlier boot'", [])
        .unwrap();
    let file = dir.file("s.db.blobs").join(DID).join(info.cid.to_string());
    assert!(file.exists(), "{}", file.display());
    file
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
fn an_image_taken_in_before_the_battery_ran_out_outlasts_the_boot() {
    let dir = TempDir::new("review18-power-loss-upload");
    let file = store_left_by_an_earlier_boot(&dir, PowerState::Awake);
    boot(&dir);
    let waking = file.exists();
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert!(
        waking && file.exists(),
        "the image for a post cut off by a battery that ran out was removed when the box \
         booted (gone at serve --waking: {}), before the wake checklist trusted the clock",
        !waking
    );
}

/// The control: the same image, with a wind-down before the power went,
/// is kept through `serve --waking` and `wake`, as 72dbb28 has it.
#[test]
fn control_an_image_taken_in_before_a_wind_down_outlasts_the_boot() {
    let dir = TempDir::new("review18-power-loss-upload-control");
    let file = store_left_by_an_earlier_boot(&dir, PowerState::WindingDown);
    boot(&dir);
    assert!(file.exists());
    let woken = solarpds(&dir, &["wake", "s.db"]);
    assert!(woken.status.success(), "{}", text(&woken));
    assert!(file.exists());
}
