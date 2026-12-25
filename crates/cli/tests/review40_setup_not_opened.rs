//! Review 40, the guide: what the program says of a store that it cannot open for
//! another reason than whose it is.
//!
//! Since a store of another user's is told by what SQLite says, which is "unable to
//! open" whatever the reason, every such reason is put down to the owner: "run this
//! as the user whose it is, and see that its folder and every file beside it are that
//! user's". On a disk that has become read-only, as an SD card does once it fails, or
//! in a place that the service file keeps closed to the server (`ProtectSystem=strict`,
//! for a store on another disk), that sends whoever reads it to `chown`, and what is
//! wrong is not said at all. The same with a folder in place of the store.
//!
//! The one on a read-only disk needs root, to have one. Without it nothing is tried
//! there, and that is said.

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
use std::fs;
use std::process::Command;

const PROGRAM: &str = env!("CARGO_BIN_EXE_solarpds");
const DID: &str = "did:web:a.example.com";

/// What a command said, which has to have failed.
fn refused(mut command: Command) -> String {
    let ran = command.output().unwrap();
    let said = String::from_utf8_lossy(&[ran.stdout, ran.stderr].concat()).into_owned();
    assert!(!ran.status.success(), "{said}");
    said
}

/// The owner is not what is wrong, so nobody is to be sent there.
fn blames_nobody(said: &str) {
    assert!(
        !said.contains("run this as the user whose it is"),
        "it is this user's, and no other user could open it either: {said}"
    );
}

fn store(dir: &TempDir) -> String {
    let path = dir.file("s.db").to_str().unwrap().to_owned();
    let made = Command::new(PROGRAM)
        .args(["create-account", &path, DID])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    path
}

#[test]
fn a_disk_that_became_read_only_is_not_somebody_elses_store() {
    let dir = TempDir::new("review40-read-only");
    let path = store(&dir);
    let mut command = Command::new("unshare");
    command.args(["-m", "sh", "-c"]).arg(
        "mount --make-rprivate / && mount --bind \"$1\" \"$1\" && \
         mount -o remount,bind,ro \"$1\" || exit 77; exec \"$2\" accounts \"$3\"",
    );
    command.arg("sh").arg(&dir.0).args([PROGRAM, &path]);
    let ran = command.output();
    if !ran.is_ok_and(|ran| ran.status.code() == Some(1)) {
        eprintln!("nothing was tried: only root can have a disk that is read-only");
        return;
    }
    let said = refused(command);
    assert!(said.contains(&path), "{said}");
    blames_nobody(&said);
}

#[test]
fn a_folder_in_place_of_the_store_is_not_somebody_elses_store() {
    let dir = TempDir::new("review40-folder");
    let folder = dir.file("folder");
    fs::create_dir(&folder).unwrap();
    let mut command = Command::new(PROGRAM);
    command.arg("accounts").arg(&folder);
    blames_nobody(&refused(command));
}

#[test]
fn no_file_left_to_open_is_not_somebody_elses_store() {
    let dir = TempDir::new("review40-files");
    let path = store(&dir);
    let mut command = Command::new("sh");
    // Standard input, output and error, and two more: one short of what SQLite takes.
    command.args(["-c", "ulimit -n 5; exec \"$1\" accounts \"$2\"", "sh"]);
    command.args([PROGRAM, &path]);
    blames_nobody(&refused(command));
}
