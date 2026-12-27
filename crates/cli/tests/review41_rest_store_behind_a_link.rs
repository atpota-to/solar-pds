//! Review of what is said of a store that cannot be opened where its path is a link, as
//! to a disk that is not the system's.
//!
//! SQLite follows the link and has its files beside the store itself. `not_opened` in
//! `crates/store/src/lib.rs` looked for them beside the link, found none, and left it at
//! SQLite's own words, "database: unable to open database file": no path, no reason and
//! nothing to do. Before the reasons were told apart, this case was told as any other,
//! with the store's path and whose it has to be. It looks where the link leads now, and
//! where it finds nothing it still names the store.
//!
//! It needs root, to be another user. Without it nothing is tried, and that is said.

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
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, chown, symlink};
use std::os::unix::process::CommandExt;
use std::process::Command;

/// Whoever the server runs as.
const SERVER: u32 = 12_345;

#[test]
fn a_file_of_roots_beside_a_store_behind_a_link_is_named_too() {
    let dir = TempDir::new("review41-link");
    let disk = dir.file("disk");
    fs::create_dir(&disk).unwrap();
    if chown(&disk, Some(SERVER), Some(SERVER)).is_err() {
        eprintln!("nothing was tried: only root can give a folder to somebody else");
        return;
    }
    fs::set_permissions(&dir.0, Permissions::from_mode(0o755)).unwrap();
    // Where it is built may be closed to everybody else.
    let program = dir.file("program");
    fs::copy(env!("CARGO_BIN_EXE_solarpds"), &program).unwrap();
    let run = |args: &[&str]| {
        let mut command = Command::new(&program);
        let ran = command.args(args).current_dir("/").uid(SERVER).gid(SERVER);
        let ran = ran.output().unwrap();
        let said = String::from_utf8_lossy(&[ran.stdout, ran.stderr].concat()).into_owned();
        (ran.status.success(), said)
    };
    let there = disk.join("s.db");
    let (ok, said) = run(&[
        "create-account",
        there.to_str().unwrap(),
        "did:web:a.example.com",
    ]);
    assert!(ok, "{said}");
    let link = dir.file("link.db");
    symlink(&there, &link).unwrap();
    let link = link.to_str().unwrap();
    let (ok, said) = run(&["accounts", link]);
    assert!(ok, "{said}");

    // As a command run without `sudo -u solarpds` leaves one that ended badly.
    let beside = disk.join("s.db-wal");
    fs::write(&beside, "something").unwrap();
    fs::set_permissions(&beside, Permissions::from_mode(0o600)).unwrap();
    let (ok, said) = run(&["accounts", link]);
    assert!(!ok, "{said}");
    assert!(
        said.contains("s.db-wal cannot be opened: Permission denied"),
        "neither which file it is nor why is said: {said}"
    );

    // Nothing is wrong with any file, but the folder is not one to make files in. The
    // system is not asked about that, so SQLite's words are all there is: of this store.
    fs::remove_file(&beside).unwrap();
    chown(&disk, Some(0), Some(0)).unwrap();
    let (ok, said) = run(&["accounts", link]);
    assert!(!ok, "{said}");
    let there = there.to_str().unwrap();
    let why = "cannot be opened: attempt to write a readonly database";
    assert_eq!(said, format!("solarpds: {there} {why}\n"));
}
