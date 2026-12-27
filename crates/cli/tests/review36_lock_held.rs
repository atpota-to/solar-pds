//! Root runs `wind-down` and `wake` on a store that somebody else has, who can put what
//! they like in the store's folder, and has put something where the lock goes. Root
//! gives them nothing that was there already, writes nothing in it, and makes nothing
//! where a link leads.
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
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
use std::path::PathBuf;
use std::process::Command;

/// Whoever has the store.
const SERVER: u32 = 65_534;

/// Runs the program as root, in the folder that the store is in. Whether it came to its
/// end, and what it said.
fn solarpds(dir: &TempDir, args: &[&str]) -> (bool, String) {
    let ran = Command::new(env!("CARGO_BIN_EXE_solarpds"))
        .args(args)
        .current_dir(dir.file("home"))
        .output()
        .unwrap();
    let said = [ran.stdout, ran.stderr].concat();
    (
        ran.status.success(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

/// A store that is somebody else's, with a folder beside it that is root's; `None` if
/// this is not root.
fn theirs(name: &str) -> Option<(TempDir, PathBuf)> {
    let dir = TempDir::new(name);
    let (home, roots) = (dir.file("home"), dir.file("roots"));
    fs::create_dir(&home).unwrap();
    fs::create_dir(&roots).unwrap();
    if chown(&home, Some(SERVER), Some(SERVER)).is_err() {
        eprintln!("nothing was tried: only root can give a folder to somebody else");
        return None;
    }
    let made = solarpds(&dir, &["create-account", "s.db", "did:web:a.example.com"]);
    assert!(made.0, "{}", made.1);
    for file in fs::read_dir(&home).unwrap() {
        chown(file.unwrap().path(), Some(SERVER), Some(SERVER)).unwrap();
    }
    Some((dir, roots))
}

/// Both commands, one after the other.
fn both(dir: &TempDir) -> String {
    [["wind-down", "s.db"], ["wake", "s.db"]]
        .map(|args| solarpds(dir, &args).1)
        .concat()
}

#[test]
fn a_file_of_roots_that_the_lock_is_a_link_to_stays_as_it_is_and_roots() {
    let Some((dir, roots)) = theirs("r36-lock-link") else {
        return;
    };
    let (secret, lock) = (roots.join("secret"), dir.file("home/s.db.wind-down"));
    for hard in [false, true] {
        fs::write(&secret, "root's").unwrap();
        fs::set_permissions(&secret, Permissions::from_mode(0o600)).unwrap();
        if hard {
            fs::hard_link(&secret, &lock).unwrap();
        } else {
            symlink(&secret, &lock).unwrap();
        }
        let said = both(&dir);
        let is = fs::metadata(&secret).unwrap();
        assert_eq!((is.uid(), is.mode() & 0o777), (0, 0o600), "{said}");
        assert_eq!(fs::read(&secret).unwrap(), b"root's", "{said}");
        fs::remove_file(&lock).unwrap();
    }
}

#[test]
fn nothing_is_made_where_a_link_leads() {
    let Some((dir, roots)) = theirs("r36-lock-dangling") else {
        return;
    };
    symlink(roots.join("new"), dir.file("home/s.db.wind-down")).unwrap();
    let said = both(&dir);
    assert_eq!(fs::read_dir(&roots).unwrap().count(), 0, "{said}");
}
