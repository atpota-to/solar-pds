//! Second review, of the mend for moving-6: who has the files of blobs, and who
//! can get to them, when a command that is run as root works on the store of a
//! server that runs as somebody else.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{TempDir, key};
use solarpds_drisl::Cid;
use solarpds_store::Store;
use solarpds_testkit::run;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
/// Far enough ahead that opening the store clears nothing.
const START: u64 = 4_000_000_000_000_000;
const PICTURE: &[u8] = b"\x89PNG for the few";
/// Whom the server runs as.
const SERVER: u32 = 12_345;
/// Says where the store is to the test that stands in for a command.
const AT: &str = "SOLARPDS_REVIEW32_STORE";

/// Stands in for a command that brings a picture, as `move-in` does. It does
/// nothing unless another test here runs it.
#[test]
fn a_command() {
    let Some(at) = std::env::var_os(AT) else {
        return;
    };
    let store = Store::open_existing(Path::new(&at)).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .upload_blob(&account, &mut &PICTURE[..], "image/png", START)
        .unwrap();
}

/// Runs that as root, with files made as `umask` says.
fn as_root(at: &Path, umask: &str) {
    let ran = Command::new("sh")
        .args(["-c", &format!("umask {umask}; exec \"$0\" \"$@\"")])
        .args(run::words(std::env::current_exe().unwrap()))
        .args(["--exact", "a_command"])
        .env(AT, at)
        .output()
        .unwrap();
    assert!(ran.status.success(), "{ran:?}");
}

/// Whether whoever the server runs as can read a file.
fn server_reads(file: &Path) -> bool {
    let read = Command::new("cat")
        .arg(file)
        .uid(SERVER)
        .gid(SERVER)
        .output()
        .unwrap();
    read.status.success() && read.stdout == PICTURE
}

/// A store that belongs to the server, unless this is not run as root.
fn servers_store(dir: &TempDir) -> Option<std::path::PathBuf> {
    let at = dir.file("s.db");
    let store = Store::open(&at).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    drop(store);
    if chown(&at, Some(SERVER), Some(SERVER)).is_err() {
        eprintln!("nothing was tried: only root can give a file to somebody else");
        return None;
    }
    Some(at)
}

fn brought_under(umask: &str) {
    let dir = TempDir::new(&format!("review32-pages-umask-{umask}"));
    let Some(at) = servers_store(&dir) else {
        return;
    };
    as_root(&at, umask);
    let folder = dir.file(&format!("s.db.blobs/{DID}"));
    assert_eq!(fs::metadata(&folder).unwrap().uid(), SERVER);
    let file = folder.join(Cid::of_raw(PICTURE).to_string());
    let meta = fs::metadata(&file).unwrap();
    assert!(
        server_reads(&file),
        "with umask {umask} the file is {}'s with mode {:o}, and the server cannot read it",
        meta.uid(),
        meta.permissions().mode() & 0o777
    );
}

#[test]
fn a_picture_that_a_command_brought_can_be_read_by_the_server() {
    brought_under("022");
}

#[test]
fn and_where_root_makes_its_files_its_own_alone() {
    brought_under("077");
}

/// A link that is planted where an account's folder is to be is not given to
/// anybody, nor closed, nor what it leads to.
#[test]
fn a_link_in_the_place_of_a_folder_changes_nothing_elsewhere() {
    let dir = TempDir::new("review32-pages-planted");
    let Some(at) = servers_store(&dir) else {
        return;
    };
    let (roots, blobs) = (dir.file("roots"), dir.file("s.db.blobs"));
    fs::create_dir(&roots).unwrap();
    fs::set_permissions(&roots, fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir(&blobs).unwrap();
    symlink(&roots, blobs.join(DID)).unwrap();
    as_root(&at, "022");
    as_root(&at, "022");
    let meta = fs::metadata(&roots).unwrap();
    assert_eq!((meta.uid(), meta.permissions().mode() & 0o777), (0, 0o755));

    // A link to nothing: no folder is made where it leads.
    fs::remove_file(blobs.join(DID)).unwrap();
    symlink(dir.file("nothing"), blobs.join(DID)).unwrap();
    let store = Store::open_existing(&at).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let input = &mut &PICTURE[..];
    assert!(
        store
            .upload_blob(&account, input, "image/png", START)
            .is_err()
    );
    assert!(!dir.file("nothing").exists());
}
