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
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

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
    assert!(refused(&theirs).contains("s.db-wal is there, which a store has while it is in use"));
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
    let woken = Store::open_existing(&used.join("s.db")).unwrap();
    woken
        .set_power(PowerState::Awake, None, START + 20)
        .unwrap();
    // While it is in use it has more files beside it.
    assert!(refused(&used).contains("s.db-wal is there"));
    drop(woken);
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
    let held = fs::File::open(&stick).unwrap();
    held.lock().unwrap();
    match copy(&store, &stick, START) {
        Err(Error::BadFolder(why)) => assert!(why.contains("another copy is being made"), "{why}"),
        other => panic!("{other:?}"),
    }
    drop(held);
    copy(&store, &stick, START).unwrap();
}

/// Says that it is over once it goes, also if that is because something failed.
struct Done<'a>(&'a AtomicBool);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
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
    let is_done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let is_done = &is_done;
        let writer = scope.spawn(move || {
            let mut n = 0;
            while !is_done.load(Ordering::SeqCst) {
                let began = Instant::now();
                write(&store, &format!("b{n:04}"), "more", START + 1_000 + n);
                n += 1;
                // SQLite has no queue: beside one that writes without a pause the other may not
                // get its turn in five seconds, as under an emulator.
                std::thread::sleep(began.elapsed());
            }
            n
        });
        // Or the writer would go on for ever if anything here fails.
        let done = Done(is_done);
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
        drop(done);
        assert!(i64::try_from(writer.join().unwrap()).unwrap() >= last);
    });
    let again = put_back(&dir, &stick);
    assert_eq!(again.quick_check().unwrap(), None);
    let mut car = Vec::new();
    let report = again.export_repo(DID, &mut car).unwrap();
    assert!(report.records >= 200);
}

/// A card that was copied whole and put aside has the same secrets as the one in use, and so has
/// a store that an older copy was put back as.
#[test]
fn an_older_store_does_not_take_the_place_of_a_newer_copy() {
    let (dir, store, stick) = begin("older");
    let refused = |store: &Store, to: &Path, now| match copy(store, to, now) {
        Err(Error::BadFolder(why)) => why,
        other => panic!("{other:?}"),
    };
    copy(&store, &stick, START).unwrap();
    // The card, as it was then.
    store.checkpoint().unwrap();
    let spare = dir.file("spare");
    fs::create_dir(&spare).unwrap();
    fs::set_permissions(&spare, Permissions::from_mode(0o700)).unwrap();
    fs::copy(dir.file("box/s.db"), spare.join("s.db")).unwrap();

    write(&store, "one", "first", START + 1);
    upload(&store, DID, b"\x89PNG");
    copy(&store, &stick, START + 1).unwrap();
    let was = (files(&stick), fs::read(stick.join("s.db")).unwrap());
    let spare = Store::open(&spare.join("s.db")).unwrap();
    // Whatever is written there, and whatever the clock says.
    write(&spare, "two", "second", START + 2);
    for now in [START - 9, START + 9] {
        let why = refused(&spare, &stick, now);
        assert!(why.contains("may be newer than what is here"), "{why}");
        assert!(why.contains("s.db.blobs with it"), "{why}");
    }
    assert!(spare.copies().unwrap().made(&stick).is_err());
    // Nor once it has made copies of its own.
    let second = dir.file("second");
    fs::create_dir(&second).unwrap();
    copy(&spare, &second, START + 10).unwrap();
    refused(&spare, &stick, START + 11);
    refused(&store, &second, START + 11);
    assert_eq!((files(&stick), fs::read(stick.join("s.db")).unwrap()), was);

    // Two sticks that take turns, and the store that one of them was put back as.
    let third = dir.file("third");
    fs::create_dir(&third).unwrap();
    for (now, to) in [(12, &third), (13, &stick), (14, &third), (15, &stick)] {
        copy(&store, to, START + now).unwrap();
    }
    let again = put_back(&dir, &stick);
    assert_eq!(read(&again, "one"), read(&store, "one"));
    copy(&again, &stick, START + 16).unwrap();
    copy(&again, &third, START + 17).unwrap();
}

/// Of copies that came to nothing there is nothing to be known: a stick that is full for weeks
/// would else take the place of all that were made.
#[test]
fn a_copy_that_came_to_nothing_is_not_kept_in_mind() {
    let (dir, store, stick) = begin("nothing");
    let count = || {
        let db = rusqlite::Connection::open(dir.file("box/s.db")).unwrap();
        let sql = "SELECT length(value) / 8 FROM secret WHERE name = 'copies made'";
        db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap()
    };
    copy(&store, &stick, START).unwrap();
    assert_eq!(count(), 1);
    upload(&store, DID, b"\x89PNG");
    fs::write(stick.join("s.db.blobs"), b"in the way").unwrap();
    for now in 1..5 {
        assert!(copy(&store, &stick, START + now).is_err());
    }
    assert_eq!(count(), 1);
    assert_eq!(store.copies().unwrap().made(&stick).unwrap(), Some(START));
    fs::remove_file(stick.join("s.db.blobs")).unwrap();
    // The list has an end, and the oldest go.
    let db = rusqlite::Connection::open(dir.file("box/s.db")).unwrap();
    let many: Vec<u8> = (0..9_999).flat_map(u64::to_be_bytes).collect();
    let sql = "UPDATE secret SET value = CAST(?1 || value AS BLOB) WHERE name = 'copies made'";
    db.execute(sql, [many]).unwrap();
    assert_eq!(count(), 10_000);
    copy(&store, &stick, START + 5).unwrap();
    assert_eq!(count(), 10_000);
    copy(&store, &stick, START + 6).unwrap();
}

/// A stick in each of two slots, or the command while the server makes one.
#[test]
fn of_two_that_are_made_at_once_both_are_known() {
    let (dir, store, stick) = begin("both");
    let other = dir.file("other");
    fs::create_dir(&other).unwrap();
    for round in 0..10 {
        let [one, two] = [&stick, &other].map(|to| store.copies().unwrap().begin(to).unwrap());
        std::thread::scope(|scope| {
            for (n, copying) in [(1, one), (2, two)] {
                scope.spawn(move || copying.run(START + 2 * round + n).unwrap());
            }
        });
        let copies = store.copies().unwrap();
        for (n, to) in [(1, &stick), (2, &other)] {
            assert_eq!(copies.made(to).unwrap(), Some(START + 2 * round + n));
        }
    }
}

/// The command makes one in the same folder between the moment when the server has got ready and
/// the moment when it begins.
#[test]
fn one_that_was_made_there_just_before_is_known() {
    let (_dir, store, stick) = begin("before");
    copy(&store, &stick, START).unwrap();
    let copies = store.copies().unwrap();
    copy(&store, &stick, START + 1).unwrap();
    let ready = copies.begin(&stick).unwrap();
    copy(&store, &stick, START + 2).unwrap();
    ready.run(START + 3).unwrap();
}

/// With the time of the one before, another store that knows of that one could take its place.
#[test]
fn a_store_that_is_only_busy_makes_none_by_an_old_time() {
    let (dir, store, stick) = begin("busy");
    copy(&store, &stick, START).unwrap();
    let ready = store.copies().unwrap().begin(&stick).unwrap();
    let another = rusqlite::Connection::open(dir.file("box/s.db")).unwrap();
    another.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(ready.run(START + 1).unwrap_err().is_busy());
    another.execute_batch("ROLLBACK").unwrap();
    copy(&store, &stick, START + 2).unwrap();
}

/// The first one takes the longest, and power can go meanwhile. What it had brought by then is
/// this store's, also once that is gone from the store.
#[test]
fn a_first_copy_that_was_cut_off_is_gone_on_with() {
    let (_dir, store, stick) = begin("cut-off");
    let gone = upload(&store, DID, b"\x89PNG one");
    upload(&store, OTHER, b"\x89PNG two");
    // Something that cannot be got over at the second account.
    let in_the_way = stick.join(format!("s.db.blobs/{}/.incoming-copy", hashed(OTHER)));
    fs::create_dir_all(&in_the_way).unwrap();
    copy(&store, &stick, START).unwrap_err();
    let brought = format!("s.db.blobs/{}/{gone}", hashed(DID));
    assert!(stick.join(&brought).exists() && !stick.join("s.db").exists());
    fs::remove_dir(&in_the_way).unwrap();

    let day = 86_400_000_000;
    assert_eq!(store.clear_unused_blobs(START + day).unwrap(), 2);
    let kept = upload(&store, OTHER, b"\x89PNG three");
    copy(&store, &stick, START + day).unwrap();
    let has = [
        "s.db".to_owned(),
        format!("s.db.blobs/{}/{kept}", hashed(OTHER)),
    ];
    assert_eq!(files(&stick), BTreeSet::from(has));
}

/// Those pictures may be nowhere else by now, if the store was lost along with that copy.
#[test]
fn a_first_copy_that_was_cut_off_is_not_gone_on_with_by_an_older_store() {
    let (dir, store, stick) = begin("cut-off-older");
    let other_stick = dir.file("other stick");
    fs::create_dir(&other_stick).unwrap();
    let in_the_way = stick.join(format!("s.db.blobs/{}/.incoming-copy", hashed(OTHER)));
    fs::create_dir_all(&in_the_way).unwrap();
    upload(&store, OTHER, b"\x89PNG one");
    copy(&store, &stick, START).unwrap_err();
    // This one knows of the first time, and not of the second.
    copy(&store, &other_stick, START + 1).unwrap();
    let new = upload(&store, DID, b"\x89PNG two");
    copy(&store, &stick, START + 2).unwrap_err();
    fs::remove_dir(&in_the_way).unwrap();
    let has = files(&stick);
    assert!(has.contains(&format!("s.db.blobs/{}/{new}", hashed(DID))));

    let older = put_back(&dir, &other_stick);
    match copy(&older, &stick, START + 3) {
        Err(Error::BadFolder(why)) => assert!(why.contains("not this store's"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(files(&stick), has);
    copy(&store, &stick, START + 4).unwrap();
    assert!(!files(&stick).iter().any(|name| name.contains("begun")));
}

/// Nobody can look then whether the mark is there, and it is once the stick is back.
#[test]
fn a_first_copy_whose_stick_went_away_is_gone_on_with() {
    let (dir, store, stick) = begin("went-away");
    let mut all = [1, 2, 3].map(|n| upload(&store, DID, &[0x89, n]));
    // As they are brought.
    all.sort_by_key(|cid| Cid::parse(cid).unwrap().as_bytes().to_vec());
    // The copy waits at the second until somebody writes here.
    let second = dir.file(&format!("box/s.db.blobs/{DID}/{}", all[1]));
    let bytes = fs::read(&second).unwrap();
    fs::remove_file(&second).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&second).status();
    assert!(made.unwrap().success());
    let (copying, away) = (
        store.copies().unwrap().begin(&stick).unwrap(),
        dir.file("away"),
    );
    std::thread::scope(|scope| {
        let copy = scope.spawn(|| copying.run(START));
        let mut waits = fs::OpenOptions::new().write(true).open(&second).unwrap();
        fs::rename(&stick, &away).unwrap();
        waits.write_all(&bytes).unwrap();
        drop(waits);
        copy.join().unwrap().unwrap_err();
    });
    fs::rename(&away, &stick).unwrap();
    assert!(files(&stick).iter().any(|name| name.ends_with(&all[0])));

    fs::remove_file(&second).unwrap();
    fs::write(&second, &bytes).unwrap();
    let day = 86_400_000_000;
    assert_eq!(store.clear_unused_blobs(START + day).unwrap(), 3);
    copy(&store, &stick, START + day).unwrap();
    assert_eq!(files(&stick), BTreeSet::from(["s.db".to_owned()]));
}

/// Another store that finds nothing yet but the mark has its copy there.
#[test]
fn a_mark_goes_with_the_first_copy_that_is_done() {
    let (dir, store, stick) = begin("mark");
    upload(&store, DID, b"\x89PNG one");
    let in_the_way = stick.join(format!("s.db.blobs/{}/.incoming-copy", hashed(DID)));
    fs::create_dir_all(&in_the_way).unwrap();
    copy(&store, &stick, START).unwrap_err();
    fs::remove_dir(&in_the_way).unwrap();
    assert!(files(&stick).iter().any(|name| name.contains("begun")));

    let theirs = dir.file("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::set_permissions(&theirs, Permissions::from_mode(0o700)).unwrap();
    let another = Store::open(&theirs.join("s.db")).unwrap();
    another.create_account(OTHER, &key(), START).unwrap();
    let theirs = upload(&another, OTHER, b"\x89PNG two");
    copy(&another, &stick, START).unwrap();
    // Somebody moves the file away, and not what belongs to it.
    fs::remove_file(stick.join("s.db")).unwrap();
    match copy(&store, &stick, START + 1) {
        Err(Error::BadFolder(why)) => assert!(why.contains("not this store's"), "{why}"),
        other => panic!("{other:?}"),
    }
    let has = format!("s.db.blobs/{}/{theirs}", hashed(OTHER));
    assert_eq!(files(&stick), BTreeSet::from([has]));
}

/// `cp -r` and `rsync -a` leave links as they are, and one can lead from the copy into the store.
#[test]
fn a_copy_with_links_to_the_stores_own_files_is_refused() {
    let (dir, store, stick) = begin("linked");
    let first = upload(&store, DID, b"\x89PNG one");
    let own = dir.file(&format!("box/s.db.blobs/{DID}"));
    copy(&store, &stick, START).unwrap();
    for name in [hashed(DID), DID.to_owned()] {
        let link = stick.join("s.db.blobs").join(name);
        fs::remove_dir_all(&link).ok();
        symlink(&own, &link).unwrap();
        fs::write(own.join(Cid::of_raw(b"new").to_string()), b"new").unwrap();
        match copy(&store, &stick, START + 1) {
            Err(Error::BadFolder(why)) => assert!(why.contains("is a link"), "{why}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(files(&own).len(), 2);
        fs::remove_file(&link).unwrap();
    }
    copy(&store, &stick, START + 2).unwrap();
    assert!(files(&stick).iter().any(|name| name.ends_with(&first)));
}

/// Whoever is told to move the file of another copy away may leave its pictures where they are.
#[test]
fn the_pictures_of_another_copy_are_left_alone() {
    let (dir, store, stick) = begin("pictures");
    let theirs = dir.file("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::set_permissions(&theirs, Permissions::from_mode(0o700)).unwrap();
    let another = Store::open(&theirs.join("s.db")).unwrap();
    another.create_account(DID, &key(), START).unwrap();
    another
        .create_account("did:web:third.example", &key(), START)
        .unwrap();
    // Of an account that is in both, and of one that is not.
    for did in [DID, "did:web:third.example"] {
        fs::remove_dir_all(stick.join("s.db.blobs")).ok();
        fs::remove_file(stick.join("s.db")).ok();
        let old = upload(&another, did, did.as_bytes());
        copy(&another, &stick, START).unwrap();
        fs::remove_file(stick.join("s.db")).unwrap();
        let was = files(&stick);
        assert!(was.iter().any(|name| name.ends_with(&old)));
        match copy(&store, &stick, START) {
            Err(Error::BadFolder(why)) => {
                assert!(why.contains("s.db.blobs has pictures or videos"), "{why}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(files(&stick), was);
    }
    // The first copy of this one, cut off before it had its file, is gone on with.
    fs::remove_dir_all(stick.join("s.db.blobs")).unwrap();
    upload(&store, DID, b"\x89PNG one");
    copy(&store, &stick, START).unwrap();
    fs::remove_file(stick.join("s.db")).unwrap();
    upload(&store, DID, b"\x89PNG two");
    assert_eq!(copy(&store, &stick, START + 1).unwrap().files, 1);
}

/// The command may be run as root, in a folder that belongs to somebody else.
#[test]
fn a_link_that_is_put_in_the_way_is_not_followed() {
    let (dir, store, stick) = begin("links");
    let name = upload(&store, DID, b"\x89PNG");
    let folder = stick.join("s.db.blobs").join(hashed(DID));
    fs::create_dir_all(&folder).unwrap();
    let kept = dir.file("kept");
    fs::write(&kept, b"somebody's letters").unwrap();
    symlink(&kept, stick.join("s.db.partial")).unwrap();
    symlink(&kept, folder.join(".incoming-copy")).unwrap();
    copy(&store, &stick, START).unwrap();
    assert_eq!(fs::read(&kept).unwrap(), b"somebody's letters");
    for made in [stick.join("s.db"), folder.join(name)] {
        assert!(fs::symlink_metadata(made).unwrap().is_file());
    }
}

/// A disk with the pictures that is not mounted, or a file that a repair has taken.
#[test]
fn a_picture_that_should_be_here_and_is_not_is_named() {
    let (dir, store, stick) = begin("missing");
    let bytes = b"\x89PNG";
    let used = upload(&store, DID, bytes);
    let post = common::post_with_image("look", &Cid::of_raw(bytes), "image/png", bytes.len());
    let create = RecordWrite::Create {
        collection: POST,
        rkey: "one",
        record: &post,
    };
    store.write(DID, &[create], START).unwrap();
    // Nothing shows this one, and it may be on its way out.
    let unused = upload(&store, DID, b"\x89PNG unused");
    let folder = dir.file(&format!("box/s.db.blobs/{DID}"));
    for name in [&used, &unused] {
        fs::remove_file(folder.join(name)).unwrap();
    }
    let made = copy(&store, &stick, START).unwrap();
    assert_eq!((made.files, made.damaged), (0, vec![folder.join(&used)]));
    // Once it is back it is brought.
    fs::write(folder.join(&used), bytes).unwrap();
    let made = copy(&store, &stick, START + 1).unwrap();
    assert_eq!((made.files, made.damaged.len()), (1, 0));
}

/// Any command that looks into a copy gives the folders in it their names back, and changes how
/// the file is kept.
#[test]
fn a_copy_that_somebody_has_looked_into_is_still_one() {
    let (_dir, store, stick) = begin("looked");
    fs::set_permissions(&stick, Permissions::from_mode(0o700)).unwrap();
    let first = upload(&store, DID, b"\x89PNG one");
    copy(&store, &stick, START).unwrap();
    let was = files(&stick);
    let looked = Store::open_existing(&stick.join("s.db")).unwrap();
    assert_eq!(looked.power().unwrap().state, PowerState::Asleep);
    drop(looked);
    assert!(stick.join(format!("s.db.blobs/{DID}/{first}")).exists());
    let made = copy(&store, &stick, START + 1).unwrap();
    assert_eq!(made.files, 0);
    assert_eq!(files(&stick), was);
}

/// What is beside a file is not looked at once the file is gone, and SQLite takes it for the
/// next one's.
#[test]
fn no_copy_is_put_beside_the_log_of_another() {
    let (_dir, store, stick) = begin("log");
    for more in ["-wal", "-journal"] {
        let log = stick.join(format!("s.db{more}"));
        fs::write(&log, b"of another").unwrap();
        match copy(&store, &stick, START) {
            Err(Error::BadFolder(why)) => {
                assert!(why.contains(&format!("s.db{more} is there")), "{why}");
                // The log alone is not to be moved: what it has would be lost.
                assert!(why.contains("s.db away with the -wal"), "{why}");
            }
            other => panic!("{other:?}"),
        }
        fs::remove_file(&log).unwrap();
    }
    copy(&store, &stick, START).unwrap();
}

/// The pictures are put back after the store was already in use.
#[test]
fn pictures_that_are_put_back_late_are_found() {
    let (dir, store, stick) = begin("late");
    let first = upload(&store, DID, b"\x89PNG one");
    let second = upload(&store, DID, b"\x89PNG two");
    copy(&store, &stick, START).unwrap();
    let again = put_back(&dir, &stick);
    drop(again);
    let own = dir.file(&format!("again/s.db.blobs/{DID}"));
    let late = dir.file(&format!("again/s.db.blobs/{}", hashed(DID)));
    // Only one of them was there, and all come beside it.
    fs::create_dir(&late).unwrap();
    fs::copy(own.join(&second), late.join(&second)).unwrap();
    fs::rename(own.join(&first), late.join(&first)).unwrap();
    fs::remove_file(own.join(&second)).unwrap();
    fs::write(own.join("a letter"), b"mine").unwrap();
    drop(Store::open_existing(&dir.file("again/s.db")).unwrap());
    let kept = files(&dir.file("again/s.db.blobs"));
    let expected = [first, second, "a letter".to_owned()].map(|name| format!("{DID}/{name}"));
    assert_eq!(kept, BTreeSet::from(expected));
}

/// A folder that a disk is to be mounted on, and is not, is on the disk of the root folder, also
/// where the store has another one to itself.
#[test]
fn a_folder_on_the_machines_own_disk_is_known() {
    let (_dir, store, stick) = begin("own");
    let copies = store.copies().unwrap();
    assert!(copies.is_on_own_disk(&stick));
    assert!(copies.is_on_own_disk(Path::new("/")));
    assert!(!copies.is_on_own_disk(&stick.join("none")));
    // Of another file system on every Linux.
    assert!(!copies.is_on_own_disk(Path::new("/proc")));
}
