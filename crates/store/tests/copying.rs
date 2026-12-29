//! Copies of a store that are made while it is in use: that each is whole, that one which is
//! cut off leaves the one before, and that nothing else is ever written over.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{TempDir, key, record_bytes};
use solarpds_drisl::Cid;
use solarpds_store::{CopyMade, Error, PowerState, RecordWrite, Store};
use std::collections::BTreeSet;
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "did:web:other.example";
const POST: &str = "app.bsky.feed.post";
/// Far enough ahead that opening the store clears nothing.
const START: u64 = 4_000_000_000_000_000;

/// A store with two accounts, and a folder for its copies.
fn begin(name: &str) -> (TempDir, Store, PathBuf) {
    let dir = TempDir::new(&format!("copying-{name}"));
    fs::set_permissions(&dir.0, Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(dir.file("box")).unwrap();
    fs::create_dir(dir.file("stick")).unwrap();
    let store = Store::open(&dir.file("box/s.db")).unwrap();
    for did in [DID, OTHER] {
        store.create_account(did, &key(), START).unwrap();
    }
    let stick = dir.file("stick");
    (dir, store, stick)
}

fn copy(store: &Store, to: &Path, now: u64) -> Result<CopyMade, Error> {
    store.copies()?.begin(to)?.run(now)
}

fn write(store: &Store, rkey: &str, text: &str, now: u64) {
    let record = record_bytes(text);
    let create = RecordWrite::Create {
        collection: POST,
        rkey,
        record: &record,
    };
    store.write(DID, &[create], now).unwrap();
}

/// What a record says, as the bytes that hold its text.
fn read(store: &Store, rkey: &str) -> Option<Vec<u8>> {
    let account = store.account(DID).unwrap().unwrap();
    let record = store.record(&account, POST, rkey).unwrap();
    record.map(|record| record.bytes)
}

fn upload(store: &Store, did: &str, bytes: &[u8]) -> String {
    let account = store.account(did).unwrap().unwrap();
    let added = store.upload_blob(&account, &mut &*bytes, "image/png", START);
    added.unwrap();
    Cid::of_raw(bytes).to_string()
}

/// The names of all files under a folder, each with those of the folders above it.
fn files(folder: &Path) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        match entry.file_type().unwrap().is_dir() {
            true => all.extend(
                files(&entry.path())
                    .iter()
                    .map(|in_it| format!("{name}/{in_it}")),
            ),
            false => _ = all.insert(name),
        }
    }
    all
}

/// The name that an account's folder has in a copy.
fn hashed(did: &str) -> String {
    let hash = solarpds_drisl::sha256(did.as_bytes());
    let hex: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("did-{hex}")
}

/// Puts a copy where a store can be, as somebody does who has lost the first.
fn put_back(dir: &TempDir, stick: &Path) -> Store {
    let to = dir.file("again");
    let done = std::process::Command::new("cp")
        .arg("-r")
        .args([stick, &to])
        .status();
    assert!(done.unwrap().success());
    fs::set_permissions(&to, Permissions::from_mode(0o700)).unwrap();
    Store::open_existing(&to.join("s.db")).unwrap()
}

#[test]
fn a_copy_has_all_that_there_was_and_is_asleep() {
    let (dir, store, stick) = begin("whole");
    write(&store, "one", "first", START);
    let (ours, theirs) = (
        upload(&store, DID, b"\x89PNG"),
        upload(&store, OTHER, b"GIF89a"),
    );
    let secret = store.secret("session").unwrap();

    assert_eq!(store.copies().unwrap().made(&stick).unwrap(), None);
    let made = copy(&store, &stick, START + 5).unwrap();
    assert_eq!(
        store.copies().unwrap().made(&stick).unwrap(),
        Some(START + 5)
    );
    assert_eq!(made.path, stick.canonicalize().unwrap().join("s.db"));
    assert_eq!(made.bytes, fs::metadata(&made.path).unwrap().len());
    assert_eq!((made.files, made.damaged.len()), (2, 0));
    assert!(made.is_beside && !made.is_open, "{made:?}");
    let mode = fs::metadata(&made.path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    // Neither has a colon, which FAT does not take.
    assert_eq!(
        files(&stick),
        BTreeSet::from([
            "s.db".to_owned(),
            format!("s.db.blobs/{}/{ours}", hashed(DID)),
            format!("s.db.blobs/{}/{theirs}", hashed(OTHER)),
        ])
    );

    // The one that is in use goes on as if nothing had been.
    assert_eq!(store.power().unwrap().state, PowerState::Awake);
    write(&store, "two", "second", START + 10);

    let again = put_back(&dir, &stick);
    assert_eq!(again.power().unwrap().state, PowerState::Asleep);
    assert_eq!(read(&again, "one"), read(&store, "one"));
    assert_eq!(read(&again, "two"), None);
    assert_eq!(again.secret("session").unwrap(), secret);
    assert_eq!(again.quick_check().unwrap(), None);
    // The folders have their own names again.
    let kept = files(&dir.file("again/s.db.blobs"));
    assert_eq!(
        kept,
        BTreeSet::from([format!("{DID}/{ours}"), format!("{OTHER}/{theirs}")])
    );

    // And it is written in like any other, once it is awake.
    again
        .set_power(PowerState::Awake, None, START + 20)
        .unwrap();
    write(&again, "three", "third", START + 20);
    // What has numbers goes on from those that it had.
    let last = |store: &Store| store.events_after(0, 100).unwrap().last().unwrap().0;
    let shared = store.events_after(0, 100).unwrap();
    assert_eq!(again.events_after(0, 100).unwrap()[..3], shared[..3]);
    assert!(last(&again) > shared[shared.len() - 2].0);
}

#[test]
fn the_next_copy_brings_what_is_new_and_lets_go_of_what_is_gone() {
    let (_dir, store, stick) = begin("next");
    let first = upload(&store, DID, b"\x89PNG one");
    copy(&store, &stick, START).unwrap();
    let kept = stick.join(format!("s.db.blobs/{}/{first}", hashed(DID)));
    let was = fs::metadata(&kept).unwrap().modified().unwrap();

    let second = upload(&store, DID, b"\x89PNG two");
    write(&store, "one", "SECRETWORDS", START);
    let made = copy(&store, &stick, START + 1).unwrap();
    assert_eq!(made.files, 1);
    assert_eq!(fs::metadata(&kept).unwrap().modified().unwrap(), was);
    let has = |words: &[u8]| {
        let bytes = fs::read(stick.join("s.db")).unwrap();
        bytes.windows(words.len()).any(|some| some == words)
    };
    assert!(has(b"SECRETWORDS"));

    // Long after that nobody has taken the two up, and the record goes.
    let (collection, rkey) = (POST, "one");
    let delete = RecordWrite::Delete { collection, rkey };
    store.write(DID, &[delete], START + 2).unwrap();
    let day = 86_400_000_000;
    assert_eq!(store.clear_unused_blobs(START + day).unwrap(), 2);
    copy(&store, &stick, START + day).unwrap();
    assert_eq!(files(&stick), BTreeSet::from(["s.db".to_owned()]));
    assert!(!kept.exists() && !stick.join(second).exists());
    // Not even in a page that is not in use. The event of the write still has it, and that is
    // sent to whoever asks, so it is looked for among the tables.
    let copy = rusqlite::Connection::open(stick.join("s.db")).unwrap();
    let free: i64 = copy
        .query_row("PRAGMA freelist_count", [], |row| row.get(0))
        .unwrap();
    assert_eq!(free, 0);
}

#[test]
fn only_a_copy_of_the_same_store_is_replaced() {
    let (dir, store, stick) = begin("others");
    let refused = |to: &Path| match copy(&store, to, START) {
        Err(Error::BadFolder(why)) => why,
        other => panic!("{}: {other:?}", to.display()),
    };
    // Its own folder, by any way that leads there, and those that are in it.
    for (at, name) in ["link", "deep"].into_iter().enumerate() {
        let link = dir.file(name);
        symlink(dir.file(["box", "box/s.db.blobs"][at]), &link).unwrap();
        upload(&store, DID, b"\x89PNG");
        assert!(refused(&link).contains("is where the store is"), "{name}");
    }
    assert!(refused(&dir.file("box")).contains("is where the store is"));
    assert!(refused(&dir.file("none")).contains("No such file"));
    assert!(refused(&dir.file("box/s.db-wal")).contains("is not a folder"));
    let own = fs::read(dir.file("box/s.db")).unwrap();

    // Nor is it looked at there, or by another name that it has.
    fs::create_dir(dir.file("names")).unwrap();
    fs::hard_link(dir.file("box/s.db"), dir.file("names/s.db")).unwrap();
    let copies = store.copies().unwrap();
    for folder in ["box", "names"] {
        match copies.made(&dir.file(folder)) {
            Err(Error::BadFolder(why)) => assert!(why.contains("is the store itself"), "{why}"),
            other => panic!("{other:?}"),
        }
    }
    assert!(refused(&dir.file("names")).contains("is the store itself"));

    // Another store, whether it is in use or a copy that somebody made of it.
    let theirs = dir.file("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::set_permissions(&theirs, Permissions::from_mode(0o700)).unwrap();
    let another = Store::open(&theirs.join("s.db")).unwrap();
    assert!(refused(&theirs).contains("no copy of this store"));
    copy(&another, &stick, START).unwrap();
    let was = fs::read(stick.join("s.db")).unwrap();
    assert!(refused(&stick).contains("no copy of this store"));
    assert_eq!(fs::read(stick.join("s.db")).unwrap(), was);

    // Something else altogether, or nothing that can be read.
    for (name, what) in [("text", &b"a letter to somebody"[..]), ("empty", b"")] {
        let folder = dir.file(name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("s.db"), what).unwrap();
        assert!(refused(&folder).contains("no copy of this store"), "{name}");
        assert_eq!(fs::read(folder.join("s.db")).unwrap(), what);
    }
    // A copy that somebody has put to use, by a program that has gone since.
    let used = dir.file("used");
    fs::create_dir(&used).unwrap();
    fs::set_permissions(&used, Permissions::from_mode(0o700)).unwrap();
    copy(&store, &used, START).unwrap();
    drop(Store::open_existing(&used.join("s.db")).unwrap());
    assert!(refused(&used).contains("no copy of this store"));

    // A folder for blobs that leads to the store's own would lose what is newer than the copy.
    let linked = dir.file("linked");
    fs::create_dir(&linked).unwrap();
    symlink(dir.file("box/s.db.blobs"), linked.join("s.db.blobs")).unwrap();
    let kept = files(&dir.file("box/s.db.blobs"));
    assert!(refused(&linked).contains("its own files"));
    assert_eq!(files(&dir.file("box/s.db.blobs")), kept);
    assert!(!linked.join("s.db").exists() && !linked.join("s.db.partial").exists());
    assert_eq!(fs::read(dir.file("box/s.db")).unwrap(), own);
}

#[test]
fn what_is_not_what_its_name_says_is_named_and_not_brought() {
    let (dir, store, stick) = begin("damaged");
    let good = upload(&store, DID, b"\x89PNG good");
    copy(&store, &stick, START).unwrap();
    let bad = upload(&store, DID, b"\x89PNG soon bad");
    let folder = dir.file(&format!("box/s.db.blobs/{DID}"));
    for name in [&good, &bad] {
        fs::write(folder.join(name), b"\x89PNG is no more").unwrap();
    }
    let made = copy(&store, &stick, START + 1).unwrap();
    assert_eq!((made.files, made.damaged), (0, vec![folder.join(&bad)]));
    // The good one is still there from before.
    let there = stick.join("s.db.blobs").join(hashed(DID));
    assert_eq!(fs::read(there.join(&good)).unwrap(), b"\x89PNG good");
    assert_eq!(files(&there), BTreeSet::from([good]));
}

#[test]
fn one_that_is_ended_leaves_the_one_before() {
    let (_dir, store, stick) = begin("ended");
    upload(&store, DID, b"\x89PNG one");
    copy(&store, &stick, START).unwrap();
    let was = (files(&stick), fs::read(stick.join("s.db")).unwrap());
    write(&store, "one", "first", START);

    let copying = store.copies().unwrap().begin(&stick).unwrap();
    copying.stop().stop();
    assert!(matches!(copying.run(START + 1), Err(Error::CopyStopped)));
    assert_eq!((files(&stick), fs::read(stick.join("s.db")).unwrap()), was);
    assert_eq!(store.copies().unwrap().made(&stick).unwrap(), Some(START));

    // Nor does what a power cut leaves get in the way.
    fs::write(stick.join("s.db.partial"), vec![7; 9_000]).unwrap();
    fs::write(stick.join("s.db.partial-journal"), vec![7; 9_000]).unwrap();
    let folder = stick.join("s.db.blobs").join(hashed(DID));
    fs::write(folder.join(".incoming-copy"), b"half").unwrap();
    copy(&store, &stick, START + 2).unwrap();
    assert_eq!(files(&stick), was.0);
    assert_eq!(
        store.copies().unwrap().made(&stick).unwrap(),
        Some(START + 2)
    );
}

/// The database is the part that whoever closes the store has to wait for.
#[test]
fn one_is_ended_in_the_middle_of_the_database() {
    let (dir, store, stick) = begin("middle");
    let big = rusqlite::Connection::open(dir.file("box/s.db")).unwrap();
    let rows = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 80)
                INSERT INTO secret (name, value) SELECT 'big' || i, randomblob(1000000) FROM n";
    big.execute(rows, []).unwrap();
    let copying = store.copies().unwrap().begin(&stick).unwrap();
    let stop = copying.stop();
    std::thread::scope(|scope| {
        let making = scope.spawn(move || copying.run(START));
        let partial = stick.join("s.db.partial");
        while !fs::metadata(&partial).is_ok_and(|meta| meta.len() > 1_000_000) {
            assert!(!making.is_finished());
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        stop.stop();
        assert!(matches!(making.join().unwrap(), Err(Error::CopyStopped)));
    });
    assert!(files(&stick).is_empty());
    // Nothing holds the log any more.
    store.checkpoint().unwrap();
}

#[test]
fn two_are_not_made_in_one_folder_at_once() {
    let (_dir, store, stick) = begin("twice");
    let held = fs::File::create(stick.join("s.db.partial")).unwrap();
    held.lock().unwrap();
    match copy(&store, &stick, START) {
        Err(Error::BadFolder(why)) => assert!(why.contains("another copy is being made"), "{why}"),
        other => panic!("{other:?}"),
    }
    drop(held);
    copy(&store, &stick, START).unwrap();
}

/// Each copy is of one moment: of posts that are written one after the other it has the first
/// so many, and the repo that it has is the one with those.
#[test]
fn a_copy_is_of_one_moment_while_somebody_writes() {
    let (dir, store, stick) = begin("moment");
    for n in 0..200 {
        write(&store, &format!("a{n:04}"), &"x".repeat(2_000), START + n);
    }
    let path = store.path().to_owned();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let done = &done;
        let writer = scope.spawn(move || {
            let mut n = 0;
            while !done.load(Ordering::SeqCst) {
                write(&store, &format!("b{n:04}"), "more", START + 1_000 + n);
                n += 1;
            }
            n
        });
        // As a server does it, which has the store in one thread and this in another.
        let reader = Store::open_untidied(&path).unwrap();
        let mut last = 0;
        for round in 0..5 {
            copy(&reader, &stick, START + round).unwrap();
            let copy = rusqlite::Connection::open(stick.join("s.db")).unwrap();
            let (count, latest): (i64, Option<String>) = copy
                .query_row(
                    "SELECT count(*), max(rkey) FROM record WHERE rkey > 'b'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(latest, (count > 0).then(|| format!("b{:04}", count - 1)));
            assert!(count >= last);
            last = count;
        }
        done.store(true, Ordering::SeqCst);
        assert!(i64::try_from(writer.join().unwrap()).unwrap() >= last);
    });
    let again = put_back(&dir, &stick);
    assert_eq!(again.quick_check().unwrap(), None);
    let mut car = Vec::new();
    let report = again.export_repo(DID, &mut car).unwrap();
    assert!(report.records >= 200);
}
