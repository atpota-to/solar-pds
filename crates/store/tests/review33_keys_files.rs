//! Third review, of the mend for pages-1: what a command that is run as root
//! makes on the store of a server that runs as somebody else is given to that
//! somebody by what was opened, the pictures too.
//!
//! Two things are asked of it here. Whether all that was brought can be read by
//! the server afterwards, also when the command was cut off and run again, or
//! when a folder was root's before. And whether whoever the server runs as can
//! have root make them a file of their own where they may make none.
//!
//! All of it needs root, and the one that cuts a command off needs `strace`.
//! Without them nothing is tried, and that is said.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir, key};
use solarpds_drisl::Cid;
use solarpds_store::{ImportOptions, Store};
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
/// Far enough ahead that opening the store clears nothing.
const START: u64 = 4_000_000_000_000_000;
const PICTURES: [&[u8]; 2] = [b"\x89PNG for the few", b"\x89PNG of the garden"];
/// Whom the server runs as.
const SERVER: u32 = 12_345;
/// Says where the store is to the test that stands in for a command.
const AT: &str = "SOLARPDS_REVIEW33_STORE";

/// Stands in for a command that brings pictures, as `move-in` and `blobs` do.
/// It does nothing unless another test here runs it.
#[test]
fn a_command() {
    let Some(at) = std::env::var_os(AT) else {
        return;
    };
    let store = Store::open_existing(Path::new(&at)).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    for picture in PICTURES {
        store
            .upload_blob(&account, &mut &picture[..], "image/png", START)
            .unwrap();
    }
}

/// Runs that as root, by way of `through`; says whether it came to its end.
fn as_root(at: &Path, through: &[&str]) -> bool {
    let this = std::env::current_exe().unwrap();
    let mut line: Vec<_> = through.iter().map(|&word| word.to_owned()).collect();
    line.push(this.to_str().unwrap().to_owned());
    let ran = Command::new(&line[0])
        .args(&line[1..])
        .args(["--exact", "a_command", "--test-threads=1"])
        .env(AT, at)
        .output()
        .unwrap();
    ran.status.success()
}

/// A store that belongs to the server, unless this is not run as root.
fn servers_store(dir: &TempDir) -> Option<PathBuf> {
    let at = dir.file("s.db");
    let store = Store::open(&at).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    drop(store);
    if chown(&at, Some(SERVER), Some(SERVER)).is_err() {
        eprintln!("nothing was tried: only root can give a file to somebody else");
        return None;
    }
    chown(&dir.0, Some(SERVER), Some(SERVER)).unwrap();
    Some(at)
}

/// Does something as whoever the server runs as; says whether it was let.
fn as_server(line: &str, with: &Path) -> bool {
    Command::new("sh")
        .args(["-c", line, "sh"])
        .arg(with)
        .uid(SERVER)
        .gid(SERVER)
        .output()
        .unwrap()
        .status
        .success()
}

/// The pictures that the server cannot read, and who has what is in its way.
fn unreadable(at: &Path) -> Vec<String> {
    let mut root = at.as_os_str().to_owned();
    root.push(".blobs");
    let root = PathBuf::from(root);
    let folder = root.join(DID);
    let has = |at: &Path| {
        fs::symlink_metadata(at).map_or("nobody".into(), |m| format!("{} {:o}", m.uid(), m.mode()))
    };
    PICTURES
        .iter()
        .map(|picture| folder.join(Cid::of_raw(picture).to_string()))
        .filter(|file| !as_server("cat \"$1\"", file))
        .map(|file| format!("{} / {} / {}", has(&root), has(&folder), has(&file)))
        .collect()
}

/// A command that is cut off can be run again, and is told to be. It is cut off
/// here at every call by which it makes, gives, fills or moves a file, and run
/// again to its end; the server then has to be able to read everything.
#[test]
fn a_command_that_was_cut_off_anywhere_and_run_again_leaves_all_to_the_server() {
    if Command::new("strace").arg("-V").output().is_err() {
        eprintln!("nothing was tried: there is no strace here");
        return;
    }
    let mut left = Vec::new();
    let mut cuts = 0;
    for call in [
        "mkdir", "fchown", "lchown", "flock", "write", "fsync", "rename",
    ] {
        // Each is counted for itself, up to one that is not made any more.
        for nth in 1..200 {
            let dir = TempDir::new(&format!("review33-keys-cut-{call}-{nth}"));
            let Some(at) = servers_store(&dir) else {
                return;
            };
            let inject = format!("inject={call}:signal=KILL:when={nth}");
            let trace = format!("trace={call}");
            let through = [
                "strace",
                "-f",
                "-o",
                "/dev/null",
                "-e",
                &trace,
                "-e",
                &inject,
            ];
            if as_root(&at, &through) {
                break;
            }
            cuts += 1;
            assert!(as_root(&at, &["env"]), "{call} {nth}");
            let bad = unreadable(&at);
            if !bad.is_empty() {
                left.push((call, nth, bad));
            }
        }
    }
    assert!(cuts > 15, "it was cut off {cuts} times");
    assert!(left.is_empty(), "of {cuts} cuts: {left:#?}");
}

/// A folder that root made and closed, and did not give away, because it was
/// made by a program from before, or could not be given then: the next command
/// that is run as root brings its pictures into it, and gives those away.
#[test]
fn pictures_brought_into_a_folder_that_was_left_to_root_can_be_read_by_the_server() {
    let dir = TempDir::new("review33-keys-left-to-root");
    let Some(at) = servers_store(&dir) else {
        return;
    };
    let folder = dir.file(&format!("s.db.blobs/{DID}"));
    fs::create_dir_all(&folder).unwrap();
    chown(dir.file("s.db.blobs"), Some(SERVER), Some(SERVER)).unwrap();
    fs::set_permissions(&folder, Permissions::from_mode(0o700)).unwrap();
    assert!(as_root(&at, &["env"]));
    assert_eq!(unreadable(&at), [""; 0]);
}

/// The same for the pictures themselves. Posts show them, so that they are kept;
/// root brought them when what it made was its own alone and not given away yet,
/// and brings them again, since the server cannot show them.
#[test]
fn pictures_that_were_left_to_root_can_be_read_by_the_server_once_they_are_brought_again() {
    let dir = TempDir::new("review33-keys-pictures-left");
    let Some(at) = servers_store(&dir) else {
        return;
    };
    let shown: Vec<_> = PICTURES.map(|p| (p.to_vec(), "image/png")).into();
    let repo = Repo::build_with_blobs(DID, 9, 1, &shown);
    fs::remove_file(&at).unwrap();
    let mut store = Store::open(&at).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    drop(store);
    chown(&at, Some(SERVER), Some(SERVER)).unwrap();
    assert!(as_root(&at, &["env"]));
    assert_eq!(unreadable(&at), [""; 0]);
    let folder = dir.file(&format!("s.db.blobs/{DID}"));
    for found in fs::read_dir(&folder).unwrap() {
        let file = found.unwrap().path();
        chown(&file, Some(0), Some(0)).unwrap();
        fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    }
    assert!(as_root(&at, &["env"]));
    assert_eq!(unreadable(&at), [""; 0]);
}

/// The control: a store and folders that are the server's from the start.
#[test]
fn pictures_brought_into_folders_of_the_servers_can_be_read_by_it() {
    let dir = TempDir::new("review33-keys-servers");
    let Some(at) = servers_store(&dir) else {
        return;
    };
    for _ in 0..2 {
        assert!(as_root(&at, &["env"]));
        assert_eq!(unreadable(&at), [""; 0]);
    }
}

/// Whoever the server runs as puts a link to a folder of root's where the
/// account's folder is to be. What root then brings goes there. It must not be
/// theirs to fill and to run: where root runs whatever is in a folder, as in
/// `/etc/cron.hourly`, that would be root's power in their hands.
#[test]
fn whoever_has_the_store_is_given_no_file_in_a_folder_of_roots() {
    let dir = TempDir::new("review33-keys-planted");
    let Some(at) = servers_store(&dir) else {
        return;
    };
    let roots = dir.file("hourly");
    fs::create_dir(&roots).unwrap();
    fs::set_permissions(&roots, Permissions::from_mode(0o755)).unwrap();
    // They may make nothing there themselves.
    assert!(!as_server("echo id > \"$1/mine\"", &roots));

    let blobs = dir.file("s.db.blobs");
    fs::create_dir(&blobs).unwrap();
    symlink(&roots, blobs.join(DID)).unwrap();
    chown(&blobs, Some(SERVER), Some(SERVER)).unwrap();
    as_root(&at, &["env"]);

    let mut theirs = Vec::new();
    for found in fs::read_dir(&roots).unwrap() {
        let file = found.unwrap().path();
        if as_server("echo id > \"$1\" && chmod 755 \"$1\"", &file) {
            let what = fs::read_to_string(&file).unwrap();
            let mode = fs::metadata(&file).unwrap().mode() & 0o7777;
            theirs.push(format!("{} {mode:o}: {what:?}", file.display()));
        }
    }
    assert!(theirs.is_empty(), "{theirs:#?}");
}
