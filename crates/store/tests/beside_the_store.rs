//! What is beside the store: a file of somebody else's stays, whatever it is called,
//! a pipe holds nobody up, and a store that others can get at gives nothing secret out
//! and takes nothing in.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Error, SPARE_BYTES, Store, WriteError};
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const NOW: u64 = 1_800_000_000_000_000;

#[test]
fn a_file_that_only_begins_like_a_scratch_file_stays() {
    let dir = TempDir::new("beside-important");
    let db = dir.file("s.db");
    drop(Store::open(&db).unwrap());
    let theirs = [
        "s.db.important",
        "s.db.imported-from-the-old-server.car",
        "s.db.import-2026-12-24.car",
    ];
    let ours = [
        "s.db.import",
        "s.db.import-4711-0",
        "s.db.import-00c0ffee00c0ffee",
    ];
    for name in theirs.into_iter().chain(ours) {
        fs::write(dir.file(name), b"any").unwrap();
    }
    drop(Store::open_existing(&db).unwrap());
    let there = |names: &[&str]| {
        let there = |name: &&str| dir.file(name).exists();
        names.iter().filter(|name| there(name)).count()
    };
    assert_eq!(
        there(&theirs),
        theirs.len(),
        "opening the store deleted some"
    );
    assert_eq!(there(&ours), 0, "what a crash left is still here");
}

/// Whoever takes in what may be larger than the disk has so much of it to give back.
#[test]
fn some_room_is_taken_on_the_disk_and_has_no_name() {
    let dir = TempDir::new("beside-some-room");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let names = || fs::read_dir(&dir.0).unwrap().count();
    let before = names();
    let room = store.some_room().unwrap();
    let is = room.metadata().unwrap();
    assert!(is.len() == SPARE_BYTES && is.blocks() * 512 >= SPARE_BYTES);
    assert_eq!((is.nlink(), names()), (0, before));
}

#[test]
fn a_pipe_among_the_blobs_holds_nobody_up() {
    let dir = TempDir::new("beside-pipe");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x37; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    drop(store);
    let folder = dir.file("s.db.blobs").join(DID);
    fs::create_dir_all(&folder).unwrap();
    let there = folder.join(".incoming-1-1");
    pipe(&there);
    let (done, wait) = mpsc::channel();
    let path = db.clone();
    std::thread::spawn(move || {
        let _ = done.send(Store::open_existing(&path).is_ok());
    });
    let opened = wait.recv_timeout(Duration::from_secs(3));
    // Lets go of the thread, whatever came of it.
    let _ = fs::OpenOptions::new().read(true).write(true).open(&there);
    assert_eq!(opened, Ok(true), "opening the store waits for the pipe");
}

/// A pipe by this name.
fn pipe(path: &Path) {
    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(made.unwrap().success());
}

/// SQLite looks for a journal whenever it opens a store, and to open a pipe is to wait
/// for whoever writes in it. So one that was left there kept every command waiting, also
/// the one that switches the account off.
#[test]
fn a_pipe_in_the_place_of_one_of_sqlites_files_is_named() {
    for beside in ["-journal", "-wal", "-shm"] {
        let dir = TempDir::new(&format!("beside-pipe{beside}"));
        let db = dir.file("s.db");
        drop(Store::open(&db).unwrap());
        // By way of a link too, since they are beside what it leads to.
        let link = dir.file("link.db");
        symlink(&db, &link).unwrap();
        let there = dir.file(&format!("s.db{beside}"));
        pipe(&there);
        for db in [db, link] {
            let (done, wait) = mpsc::channel();
            std::thread::spawn(move || {
                let said = Store::open_existing(&db)
                    .map(drop)
                    .map_err(|e| e.to_string());
                let _ = done.send(said);
            });
            let said = wait.recv_timeout(Duration::from_secs(3));
            // Lets go of the thread, whatever came of it.
            let _ = fs::OpenOptions::new().read(true).write(true).open(&there);
            let real = there.canonicalize().unwrap();
            let named = format!(
                "{} cannot be opened: it is not a plain file",
                real.display()
            );
            assert_eq!(said, Ok(Err(named)), "opening the store waits for the pipe");
        }
    }
}

/// Whether an account can be made in the store at `db`, whose key would be in it.
fn takes_a_key(db: &Path) -> Result<(), WriteError> {
    let store = Store::open(db)?;
    let key = SigningKey::from_bytes(Curve::K256, &[0x37; 32]).unwrap();
    store.create_account(DID, &key, NOW).map(|_| ())
}

#[test]
fn a_folder_that_others_may_write_in_is_no_place_for_a_key() {
    let dir = TempDir::new("beside-folder");
    let refused = |db: &Path| {
        let said = takes_a_key(db);
        matches!(said, Err(WriteError::Store(Error::OpenFolder(_))))
    };
    let folder = dir.file("folder");
    fs::create_dir(&folder).unwrap();
    let mode = |mode| fs::set_permissions(&folder, Permissions::from_mode(mode)).unwrap();
    let db = folder.join("s.db");
    // Whoever may write there can put another store in the place of this one, with
    // passwords of theirs. With a bit that keeps files whose they are, as /tmp has, too:
    // they can still put a log beside it.
    for open in [0o777, 0o1777, 0o757] {
        mode(open);
        assert!(refused(&db), "{open:o}");
        assert!(Store::open(&db).unwrap().secret("session").is_err());
    }
    // The same by way of a link, wherever that is itself.
    let (closed, link) = (dir.file("closed"), dir.file("closed/link.db"));
    fs::create_dir(&closed).unwrap();
    symlink(&db, &link).unwrap();
    assert!(refused(&link));
    mode(0o755);
    fs::set_permissions(&closed, Permissions::from_mode(0o777)).unwrap();
    assert!(refused(&link), "another link can be put there");
    takes_a_key(&db).unwrap();
}

#[test]
fn a_folder_is_the_owners_or_roots() {
    const ONE: u32 = 12_345;
    const OTHER: u32 = 12_346;
    let dir = TempDir::new("beside-owner");
    if chown(&dir.0, Some(ONE), Some(ONE)).is_err() {
        eprintln!("not tried: only root can give a folder to somebody else");
        return;
    }
    for (n, (store, folder, group, mode, taken)) in [
        (ONE, ONE, ONE, 0o700, true),
        (ONE, OTHER, OTHER, 0o755, false),
        // A folder of root's, as one is that a volume is mounted on.
        (ONE, 0, 0, 0o755, true),
        (ONE, 0, ONE, 0o2775, true),
        (ONE, 0, OTHER, 0o775, false),
        // Everybody has a group of their own on many systems.
        (ONE, ONE, ONE, 0o775, true),
        (ONE, ONE, 100, 0o775, false),
        // A container that runs as root, with a folder from outside.
        (0, ONE, ONE, 0o775, true),
    ]
    .into_iter()
    .enumerate()
    {
        let at = dir.file(&n.to_string());
        fs::create_dir(&at).unwrap();
        let db = at.join("s.db");
        drop(Store::open(&db).unwrap());
        chown(&db, Some(store), Some(store)).unwrap();
        chown(&at, Some(folder), Some(group)).unwrap();
        fs::set_permissions(&at, Permissions::from_mode(mode)).unwrap();
        let said = takes_a_key(&db);
        assert_eq!(said.is_ok(), taken, "{n}: {said:?}");
    }
}

#[test]
fn a_store_that_others_can_read_gives_no_secret_out() {
    let dir = TempDir::new("beside-open");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    store.secret("session").unwrap();
    fs::set_permissions(&db, Permissions::from_mode(0o644)).unwrap();
    let refused = |said| matches!(said, Err(Error::NotPrivate(_)));
    assert!(refused(store.plc_rotation_key().map(|_| ())));
    // What a server starts with: whoever read it can make tokens for every account.
    assert!(refused(store.secret("session").map(|_| ())));
}
