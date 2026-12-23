//! Who can get to the files of blobs. What people keep in spaces is among them,
//! so the folder an account's are in is its owner's alone, as the store is.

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
use solarpds_store::{Account, BlobAdded, KEEP_UNUSED_MICROS, Store};
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
use std::path::{Path, PathBuf};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
/// Far enough ahead that opening the store clears nothing.
const START: u64 = 4_000_000_000_000_000;
const PICTURE: &[u8] = b"\x89PNG for the few";

fn mode(at: &Path) -> u32 {
    fs::metadata(at).unwrap().permissions().mode() & 0o7777
}

fn set_mode(at: &Path, mode: u32) {
    fs::set_permissions(at, Permissions::from_mode(mode)).unwrap();
}

/// A store with an account in it, closed again.
fn store_at(dir: &TempDir, did: &str) -> PathBuf {
    let at = dir.file("s.db");
    let store = Store::open(&at).unwrap();
    store.create_account(did, &key(), START).unwrap();
    at
}

fn account(store: &Store, did: &str) -> Account {
    store.account(did).unwrap().unwrap()
}

/// Uploads the picture, and gives the folder it went into.
fn upload(store: &Store, did: &str) -> PathBuf {
    let account = account(store, did);
    let done = store
        .upload_blob(&account, &mut &PICTURE[..], "image/png", START)
        .unwrap();
    let (BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) = done;
    assert_eq!(fs::read(&info.path).unwrap(), PICTURE);
    info.path.parent().unwrap().to_owned()
}

#[test]
fn new_folders_are_their_owners_alone() {
    let dir = TempDir::new("blob-folders-new");
    let store = Store::open(&store_at(&dir, DID)).unwrap();
    let folder = upload(&store, DID);
    assert_eq!(folder, dir.file(&format!("s.db.blobs/{DID}")));
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&dir.file("s.db.blobs")), 0o700);
}

#[test]
fn a_folder_from_before_is_closed_when_the_store_is_opened() {
    // Longer than a name in a folder can be, so that the folder has another.
    let long = format!(
        "did:web:{}.{}.{}.{}.com",
        "a".repeat(62),
        "b".repeat(62),
        "c".repeat(62),
        "d".repeat(60)
    );
    for (name, did) in [("short", DID), ("long", long.as_str())] {
        let dir = TempDir::new(&format!("blob-folders-before-{name}"));
        let at = store_at(&dir, did);
        let store = Store::open(&at).unwrap();
        let folder = upload(&store, did);
        let file = folder.join(Cid::of_raw(PICTURE).to_string());
        drop(store);
        set_mode(&dir.file("s.db.blobs"), 0o755);
        set_mode(&folder, 0o755);
        set_mode(&file, 0o644);

        let store = Store::open_existing(&at).unwrap();
        assert_eq!(mode(&folder), 0o700, "{name}");
        // Which accounts there are is no secret, and the folder around them can
        // be one that others use too.
        assert_eq!(mode(&dir.file("s.db.blobs")), 0o755, "{name}");
        // What is in it goes on as before: it is found, and cleared.
        assert_eq!(fs::read(&file).unwrap(), PICTURE);
        let account = account(&store, did);
        let again = START + 1;
        store
            .upload_blob(&account, &mut &PICTURE[..], "image/png", again)
            .unwrap();
        let later = again + KEEP_UNUSED_MICROS + 1;
        assert_eq!(store.clear_unused_blobs(later).unwrap(), 1, "{name}");
        assert!(!file.exists());
    }
}

#[test]
fn a_disk_that_others_use_too_is_left_as_it_is() {
    let dir = TempDir::new("blob-folders-shared");
    let at = store_at(&dir, DID);
    let disk = dir.file("disk");
    fs::create_dir(&disk).unwrap();
    symlink(&disk, dir.file("s.db.blobs")).unwrap();
    // Somebody's pictures, a file and two links with names like an account's,
    // one of them to nothing.
    let others = disk.join("holidays");
    fs::create_dir(&others).unwrap();
    let elsewhere = dir.file("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, disk.join("did:plc:link")).unwrap();
    symlink(dir.file("nothing"), disk.join("did:plc:nothing")).unwrap();
    let file = disk.join("did.txt");
    fs::write(&file, b"did").unwrap();
    for open in [&disk, &others, &elsewhere] {
        set_mode(open, 0o755);
    }
    set_mode(&file, 0o644);

    let store = Store::open_existing(&at).unwrap();
    let folder = upload(&store, DID);
    drop(store);
    assert_eq!(mode(&folder), 0o700);
    assert!(
        disk.join(DID)
            .join(Cid::of_raw(PICTURE).to_string())
            .exists()
    );
    let store = Store::open_existing(&at).unwrap();
    assert_eq!(upload(&store, DID), folder);
    for open in [&disk, &others, &elsewhere] {
        assert_eq!(mode(open), 0o755, "{}", open.display());
    }
    assert_eq!(mode(&file), 0o644);
}

/// A command run with sudo on the store of a server that runs as somebody else:
/// the folder has to be that server's, or it could not serve what is in it.
#[test]
fn a_folder_goes_to_whoever_has_the_store() {
    const OTHER: u32 = 12_345;
    let dir = TempDir::new("blob-folders-owner");
    let at = store_at(&dir, DID);
    if chown(&at, Some(OTHER), Some(OTHER)).is_err() {
        eprintln!("nothing was tried: only root can give a file to somebody else");
        return;
    }
    let store = Store::open_existing(&at).unwrap();
    let folder = upload(&store, DID);
    for made in [&folder, &dir.file("s.db.blobs")] {
        let meta = fs::metadata(made).unwrap();
        assert_eq!((meta.uid(), meta.gid()), (OTHER, OTHER));
        assert_eq!(mode(made), 0o700);
    }

    // One that somebody else has already is neither given nor closed: closed,
    // it would keep the server out.
    drop(store);
    chown(&folder, Some(OTHER + 1), None).unwrap();
    set_mode(&folder, 0o755);
    let store = Store::open_existing(&at).unwrap();
    upload(&store, DID);
    assert_eq!(fs::metadata(&folder).unwrap().uid(), OTHER + 1);
    assert_eq!(mode(&folder), 0o755);
}
