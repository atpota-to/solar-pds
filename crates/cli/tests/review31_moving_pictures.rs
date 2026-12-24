//! Who can read what is private on the disk, after an account has moved in:
//! the pictures of its spaces as well as the store itself.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod mover;
mod review31_moving;

use mover::*;
use review31_moving::Scene;
use solarpds_testkit::run;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// What of the bytes `private` any user of the machine can read, under a
/// folder that any user can go through.
fn open_to_all(at: &Path, private: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(at).unwrap() {
        let entry = entry.unwrap();
        let (path, mode) = (entry.path(), entry.metadata().unwrap().permissions().mode());
        if path.is_dir() {
            if mode & 0o001 != 0 {
                found.extend(open_to_all(&path, private));
            }
        } else if mode & 0o004 != 0 && std::fs::read(&path).unwrap() == private {
            found.push(format!("{:o} {}", mode & 0o777, path.display()));
        }
    }
    found
}

#[test]
fn the_pictures_of_a_private_space_are_their_owners_alone() {
    let scene = Scene::coming("pictures");
    let (own, picture) = (scene.own(), b"nobody else is to see this");
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "one", "a letter", &[picture]);
    drop(there);
    // The usual umask, whatever this one is.
    let mut args = scene.in_args();
    let copied = std::process::Command::new("sh")
        .args(["-c", "umask 022; exec \"$0\" \"$@\""])
        .args(run::words(env!("CARGO_BIN_EXE_solarpds")))
        .args(args.drain(..))
        .current_dir(scene.dir.file("here.db").parent().unwrap())
        .output()
        .unwrap();
    Ran::of(&copied).done();
    let here = scene.dir.file("here.db");
    let mode = std::fs::metadata(&here).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "the store is its owner's alone");
    let mut blobs = here.into_os_string();
    blobs.push(".blobs");
    let found = open_to_all(Path::new(&blobs), picture);
    assert!(
        found.is_empty(),
        "any user of the machine can read {found:?}"
    );
}
