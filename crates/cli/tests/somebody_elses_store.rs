//! What the program says of a store that belongs to another user, as when a
//! command is run without `sudo -u solarpds`, or a new store was made by root
//! and the server cannot open it: which file it is, and what to do. Said to be
//! not there, or not said to be anything, it sends whoever reads it looking in
//! the wrong place.
//!
//! It needs root, to be two other users. Without it nothing is tried, and that
//! is said.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_testkit::run;
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::process::CommandExt;
use std::process::Command;

/// Whoever the server runs as.
const SERVER: u32 = 12_345;
/// Whoever is at the keyboard.
const PERSON: u32 = 23_456;
/// What follows the reason each time.
const WHAT_TO_DO: &str = "A store is its owner's alone: run this as the user whose it is, and see \
                          that its folder and every file beside it are that user's";

/// Runs the program as `who`. Whether it came to its end, and what it said.
fn solarpds(dir: &TempDir, who: u32, args: &[&str]) -> (bool, String) {
    // Where it is built may be closed to everybody else.
    let program = dir.file("program");
    if !program.exists() {
        let from = env!("CARGO_BIN_EXE_solarpds");
        let copied = Command::new("cp").arg(from).arg(&program).status().unwrap();
        assert!(copied.success());
        fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
    }
    let ran = run::command(&program)
        .args(args)
        .current_dir("/")
        .uid(who)
        .gid(who)
        .output()
        .unwrap();
    let said = [ran.stdout, ran.stderr].concat();
    (
        ran.status.success(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

#[test]
fn it_says_which_file_and_that_it_is_somebody_elses() {
    let dir = TempDir::new("somebody-elses-store");
    let home = dir.file("home");
    fs::create_dir(&home).unwrap();
    if chown(&home, Some(SERVER), Some(SERVER)).is_err() {
        eprintln!("nothing was tried: only root can give a folder to somebody else");
        return;
    }
    fs::set_permissions(&dir.0, Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&home, Permissions::from_mode(0o700)).unwrap();
    let at = home.join("s.db");
    let store = at.to_str().unwrap();
    let did = "did:web:a.example.com";
    let refused_for = |file: &str, who, args: &[&str]| {
        let (ok, said) = solarpds(&dir, who, args);
        assert!(!ok, "{args:?} as {who}: {said}");
        let denied = "Permission denied (os error 13)";
        assert_eq!(
            said,
            format!("solarpds: {file} cannot be opened: {denied}. {WHAT_TO_DO}\n")
        );
    };
    let refused = |who, args: &[&str]| refused_for(store, who, args);

    // Not there yet, and not to be made there either.
    refused(PERSON, &["create-account", store, did]);
    let (_, said) = solarpds(&dir, SERVER, &["accounts", store]);
    assert_eq!(said, "solarpds: there is no store at that path\n");

    // There, in a folder that only the server may look into.
    let (ok, said) = solarpds(&dir, SERVER, &["create-account", store, did]);
    assert!(ok, "{said}");
    refused(PERSON, &["accounts", store]);
    let (ok, said) = solarpds(&dir, SERVER, &["accounts", store]);
    assert!(ok && said.contains(did), "{said}");

    // Root's, in the server's folder: SQLite says no more than that it cannot.
    chown(&at, Some(0), Some(0)).unwrap();
    refused(SERVER, &["accounts", store]);
    refused(SERVER, &["serve", store, "--hostname", "a.example.com"]);

    // Only a file beside it is root's, and that is the one that is named.
    chown(&at, Some(SERVER), Some(SERVER)).unwrap();
    for beside in ["s.db-journal", "s.db-wal"] {
        let beside = home.join(beside);
        fs::write(&beside, "something").unwrap();
        fs::set_permissions(&beside, Permissions::from_mode(0o600)).unwrap();
        refused_for(beside.to_str().unwrap(), SERVER, &["accounts", store]);
        fs::remove_file(&beside).unwrap();
    }
}
