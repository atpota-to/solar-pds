//! `docs/power.md` has a copy of the store made with `wind-down`, `cp` and `wake`, and
//! does not say as whom. Whoever may write where the copies are kept is often root, while
//! the server runs as somebody else. `wind-down` leaves a file beside the store, for its
//! lock, that is root's alone then. From that day on neither `wind-down` nor `wake` can be
//! run as whoever the server runs as: a box that starts with its writes closed keeps them
//! closed. What else a command run as root makes is given to whoever has the store.
//!
//! Only root can try this. Run as anybody else, the test says so and tries nothing.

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
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::process::CommandExt;
use std::process::Command;

/// Whoever the server runs as.
const SERVER: u32 = 65_534;

/// Runs the program as `who`, in the folder that the store is in. Whether it came to
/// its end, and what it said.
fn solarpds(dir: &TempDir, who: u32, args: &[&str]) -> (bool, String) {
    // Where it is built may be closed to everybody else.
    let program = dir.file("program");
    if !program.exists() {
        let from = env!("CARGO_BIN_EXE_solarpds");
        let copied = Command::new("cp").arg(from).arg(&program).status().unwrap();
        assert!(copied.success());
        fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
    }
    let ran = Command::new(&program)
        .args(args)
        .current_dir(dir.file("home"))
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

/// The copy is made as the page says, by root, and the next night the server's own user
/// has the store closed and opened again.
#[test]
fn a_box_can_still_be_woken_by_its_own_user_after_root_has_made_a_copy() {
    let dir = TempDir::new("r35-docs-root");
    let home = dir.file("home");
    fs::create_dir(&home).unwrap();
    if chown(&home, Some(SERVER), Some(SERVER)).is_err() {
        eprintln!("nothing was tried: only root can give a folder to somebody else");
        return;
    }
    fs::set_permissions(&dir.0, Permissions::from_mode(0o755)).unwrap();
    let done = |who, args: &[&str]| {
        let (ok, said) = solarpds(&dir, who, args);
        assert!(ok, "{args:?} as {who}: {said}");
    };
    done(SERVER, &["create-account", "s.db", "did:web:a.example.com"]);
    done(0, &["wind-down", "s.db"]);
    fs::copy(home.join("s.db"), dir.file("copy.db")).unwrap();
    done(0, &["wake", "s.db"]);

    let asleep = solarpds(&dir, SERVER, &["wind-down", "s.db"]);
    let awake = solarpds(&dir, SERVER, &["wake", "s.db"]);
    assert!(
        asleep.0 && awake.0,
        "after a copy made by root, whoever the server runs as is told by `wind-down`:\n{}\nand \
         by `wake`:\n{}",
        asleep.1,
        awake.1
    );
}
