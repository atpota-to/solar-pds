//! `create-account --handle` (crates/cli/src/main.rs, `create_plc_account`)
//! sends the new DID's first operation to the PLC directory, then makes the
//! account, then gives it its handle and document. Whether the handle is
//! already another account's here is found out only at the last step, by
//! `set_identity`, after the DID has been published for good and the
//! account made. The command fails, but leaves behind a DID in the
//! directory that names this server and a handle it does not have, and an
//! account here with no handle and no document, which `create-account`
//! run again does not reuse: each try publishes another DID.
//!
//! The same order is in `move-in`'s second half: the handle is kept
//! (`keep_identity`) after the operation that names this server has gone
//! to the directory, and a handle taken here stops the move half way.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_testkit::plc::Directory;
use std::process::{Command, Output};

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

fn create(dir: &TempDir, handle: &str, url: &str) -> Output {
    solarpds(
        dir,
        &[
            "create-account",
            "s.db",
            "--handle",
            handle,
            "--hostname",
            "pds.example.com",
            "--plc",
            url,
        ],
    )
}

#[test]
fn a_handle_taken_here_is_found_out_after_the_did_is_published() {
    let dir = TempDir::new("review11-handle-taken");
    let directory = Directory::start();
    let first = create(&dir, "me.example.com", &directory.url);
    assert!(first.status.success(), "{}", text(&first));
    let second = create(&dir, "me.example.com", &directory.url);
    let third = create(&dir, "me.example.com", &directory.url);
    let listed = text(&solarpds(&dir, &["accounts", "s.db"]));
    let published = directory.ledger().all().len();
    eprintln!(
        "second: {}\nthird: {}\naccounts:\n{listed}\noperations published: {published}",
        text(&second),
        text(&third)
    );
    assert!(!second.status.success() && !third.status.success());
    assert_eq!(
        published, 1,
        "a handle already taken here was refused only after each try had published a \
         new DID naming this server: {published} DIDs, and the store lists\n{listed}"
    );
}

#[test]
fn two_different_handles_make_two_accounts() {
    // The control.
    let dir = TempDir::new("review11-handle-taken-control");
    let directory = Directory::start();
    assert!(
        create(&dir, "me.example.com", &directory.url)
            .status
            .success()
    );
    assert!(
        create(&dir, "you.example.com", &directory.url)
            .status
            .success()
    );
    assert_eq!(directory.ledger().all().len(), 2);
}
