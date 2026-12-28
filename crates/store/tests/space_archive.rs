//! A repo in a space written out as an archive: to the byte what the reference
//! writes, of one moment however others write meanwhile, and the same again
//! once it has been taken in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use rusqlite::Connection;
use solarpds_drisl::Cid;
use solarpds_space::star::{self, Item, LIMITS, Reader};
use solarpds_space::{Commit, CommitError, SetHash};
use solarpds_store::space::{ArchiveError, SpaceError, SpaceHead, SpaceWrite, archive_head};
use solarpds_store::{Error, Store};
use solarpds_testkit::run::patience;
use solarpds_testkit::{Rng, hex, read_json_vector};
use space_support::{
    ALICE, BOB, FAR, START, account, check_whole, on_disk, path, put, record, space, uri,
};
use std::collections::BTreeMap;
use std::io::{self, Read, Seek, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// Whose archives the reference's are, and of which space.
const THEIRS: &str = "did:plc:aaaabbbbccccddddeeeeffff";
const THEIR_SPACE: &str =
    "at:space/did:plc:ewvi7nxzyoun6zhxrhs64oiz/com.example.group/3kbcq3p7ad400";

/// When they were made, or a little later: 25 September 2026.
const THEN: u64 = 1_790_300_000_000_000;

/// The first part of an archive of a repo as it stands.
fn meta(did: &str, uri: &str, head: &SpaceHead) -> Vec<u8> {
    Commit {
        repo: solarpds_syntax::Did::new(did).unwrap(),
        space: space(uri),
        rev: head.rev,
        data: head.data,
    }
    .star_meta()
}

/// An archive read again: its first part, and its records.
fn read(archive: &[u8]) -> (Vec<u8>, BTreeMap<String, Vec<u8>>) {
    let mut reader = Reader::new(LIMITS);
    let (mut meta, mut records) = (Vec::new(), BTreeMap::new());
    for piece in archive.chunks(9_999) {
        reader.feed(piece);
        while let Some(item) = reader.next().unwrap() {
            match item {
                Item::Meta(bytes) => meta = bytes.to_vec(),
                Item::Pair { key, value } => {
                    let key = String::from_utf8(key.to_vec()).unwrap();
                    records.insert(key, value.to_vec());
                }
                Item::End => {}
            }
        }
    }
    reader.finish().unwrap();
    (meta, records)
}

/// The reference's records, put straight in the tables, are written out as the
/// reference writes them. Where they can be taken in, they come out the same
/// after that too.
#[test]
fn an_archive_is_to_the_byte_what_the_reference_writes() {
    let dir = TempDir::new("archive-theirs");
    let db = dir.file("s.db");
    let mut store = Store::open(&db).unwrap();
    let theirs = account(&store, THEIRS, true);
    let conn = Connection::open(&db).unwrap();
    let file = read_json_vector("../spaces/star.json");
    let (mut same, mut taken, mut mistyped, mut stricter) = (0, 0, 0, 0);
    for case in file["repos"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let (Some(whole), true) = (case["hex"].as_str(), case["accepted"] == true) else {
            continue;
        };
        let whole = hex(whole);
        let import = store.space_import_repo(&theirs, space(THEIR_SPACE), &mut &whole[..], THEN);
        match import {
            // What the reference's reader takes and is not in the data model,
            // is nested more deeply than is taken here, or names no space: the
            // tests of the format have each by name.
            Err(SpaceError::Archive(
                ArchiveError::NotARecord(_)
                | ArchiveError::TooDeep(_)
                | ArchiveError::Commit(CommitError::Field("space")),
            )) => {
                stricter += 1;
                continue;
            }
            // Some have one record under several names, whatever its type.
            Err(SpaceError::Archive(ArchiveError::WrongType(_))) => mistyped += 1,
            other => {
                let done = other.unwrap_or_else(|e| panic!("{name}: {e}"));
                let (first, records) = read(&whole);
                assert_eq!(done.data, Commit::from_star_meta(&first).unwrap().data);
                assert_eq!(written(&store, &first), whole, "{name}");
                let kept = on_disk(&conn, THEIRS, THEIR_SPACE).unwrap();
                assert_eq!(kept.records.len(), records.len(), "{name}");
                taken += 1;
            }
        }

        let (first, records) = read(&whole);
        let rows = on_disk(&conn, THEIRS, THEIR_SPACE).unwrap().rows;
        conn.execute("DELETE FROM space_record WHERE repo = ?1", [rows])
            .unwrap();
        // The last first: the order is not that of the rows.
        for (at, bytes) in records.iter().rev() {
            conn.execute(
                "INSERT INTO space_record (repo, path, cid, bytes) VALUES (?1, ?2, ?3, ?4)",
                (rows, at, Cid::of_drisl(bytes).as_bytes().as_slice(), bytes),
            )
            .unwrap();
        }
        assert_eq!(written(&store, &first), whole, "{name}");
        conn.execute("DELETE FROM space_record WHERE repo = ?1", [rows])
            .unwrap();
        conn.execute("DELETE FROM space_state WHERE repo = ?1", [rows])
            .unwrap();
        conn.execute(
            "UPDATE space_repo SET data = ?2 WHERE rows = ?1",
            (rows, SetHash::empty().data().as_slice()),
        )
        .unwrap();
        same += 1;
    }
    assert_eq!((same, taken + mistyped, stricter), (10, 10, 11));
    assert!(taken >= 6, "{taken}");
}

/// The archive of the reference's repo as it is here, with their first part.
fn written(store: &Store, first: &[u8]) -> Vec<u8> {
    let theirs = store.account(THEIRS).unwrap().unwrap();
    let head = store.space_head(&theirs, space(THEIR_SPACE));
    let head = head.unwrap().unwrap();
    let mut out = Vec::new();
    let said = store.space_archive(&head, first, &mut out).unwrap();
    assert_eq!(said, out.len() as u64);
    out
}

/// Something to write to that takes no more than so many bytes at once, and
/// keeps note of the largest piece it was given.
struct Pieces {
    whole: Vec<u8>,
    largest: usize,
}

impl Write for Pieces {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.largest = self.largest.max(bytes.len());
        let n = bytes.len().min(1_000);
        self.whole.extend_from_slice(&bytes[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn an_archive_has_every_record_in_order_and_is_put_together_a_little_at_a_time() {
    let dir = TempDir::new("archive-own");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let alice = account(&store, ALICE, true);
    let uri = uri(FAR, "room");
    let mut rng = Rng::new(21);
    let mut model: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for _ in 0..8 {
        let made: Vec<(String, Vec<u8>)> = (0..100)
            .map(|_| {
                let collection = [
                    "com.example.note",
                    "com.example.note.more",
                    "com.example.Note",
                ][rng.index(3)];
                let at = format!("{collection}/{:x}", rng.next_u64() >> 40);
                let long = if rng.chance(1, 30) { 100_000 } else { 3_000 };
                let text = "x".repeat(rng.index(long));
                (at, record(collection, &text, &[]))
            })
            .collect();
        let writes: Vec<SpaceWrite<'_>> = made.iter().map(|(at, bytes)| put(at, bytes)).collect();
        store
            .space_write(&alice, space(&uri), &writes, START)
            .unwrap();
        model.extend(made);
    }
    let head = store.space_head(&alice, space(&uri)).unwrap().unwrap();
    let meta = meta(ALICE, &uri, &head);
    let mut want = Vec::new();
    star::head(&meta, &mut want);
    for (at, bytes) in &model {
        star::pair(at.as_bytes(), bytes, &mut want);
    }
    star::end(&mut want);
    let mut out = Pieces {
        whole: Vec::new(),
        largest: 0,
    };
    let written = store.space_archive(&head, &meta, &mut out).unwrap();
    assert!(out.whole == want);
    assert_eq!(written, want.len() as u64);
    assert!(
        want.len() > 1_000_000 && out.largest < 150_000,
        "{}",
        out.largest
    );
    let read = archive_head(&mut &out.whole[..]).unwrap();
    assert_eq!(
        (read.did.as_str(), read.space.as_str()),
        (ALICE, uri.as_str())
    );
    assert_eq!((read.rev, read.data), (head.rev, head.data));
}

/// A signature is over a revision and a digest, so the records beneath it have
/// to be those and no others.
#[test]
fn an_archive_of_a_head_the_repo_has_left_is_not_written() {
    let dir = TempDir::new("archive-moved");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let alice = account(&store, ALICE, true);
    let uri = uri(FAR, "room");
    let write = |text: &str| {
        let bytes = record("com.example.note", text, &[]);
        store
            .space_write(
                &alice,
                space(&uri),
                &[put("com.example.note/a", &bytes)],
                START,
            )
            .unwrap();
        store.space_head(&alice, space(&uri)).unwrap().unwrap()
    };
    let first = write("one");
    let second = write("two");
    let mut out = Vec::new();
    let refused = store.space_archive(&first, &meta(ALICE, &uri, &first), &mut out);
    assert!(matches!(refused, Err(Error::Changed)), "{refused:?}");
    assert!(out.is_empty());
    store
        .space_archive(&second, &meta(ALICE, &uri, &second), &mut out)
        .unwrap();
    // Emptied, it has other rows and is an archive of none.
    store
        .space_clear(&alice, space(&uri), &|_| true, START)
        .unwrap();
    let refused = store.space_archive(&second, &meta(ALICE, &uri, &second), &mut out);
    assert!(matches!(refused, Err(Error::Changed)), "{refused:?}");
    let empty = store.space_head(&alice, space(&uri)).unwrap().unwrap();
    let mut out = Vec::new();
    store
        .space_archive(&empty, &meta(ALICE, &uri, &empty), &mut out)
        .unwrap();
    assert!(read(&out).1.is_empty());
    assert_eq!(empty.data, SetHash::empty().data());
}

/// For a move, whose head need not be known before: the archive and the head it
/// is of come from one look at the repo.
#[test]
fn a_repo_is_written_out_as_it_stands() {
    let dir = TempDir::new("archive-export");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let alice = account(&store, ALICE, true);
    let uri = uri(FAR, "room");
    let mut out = Vec::new();
    // Before there is anything of spaces, and where there is no repo.
    let none = store.space_export_repo(&alice, space(&uri), &mut out);
    assert!(none.unwrap().is_none());
    let bytes = record("com.example.note", "one", &[]);
    let put = put("com.example.note/a", &bytes);
    store
        .space_write(&alice, space(&uri), &[put], START)
        .unwrap();
    let elsewhere = space_support::uri(FAR, "other");
    let none = store.space_export_repo(&alice, space(&elsewhere), &mut out);
    assert!(none.unwrap().is_none());
    assert!(out.is_empty());
    let head = store
        .space_export_repo(&alice, space(&uri), &mut out)
        .unwrap()
        .unwrap();
    let there = store.space_head(&alice, space(&uri)).unwrap().unwrap();
    assert_eq!((head.rev, head.data), (there.rev, there.data));
    let mut same = Vec::new();
    store
        .space_archive(&there, &meta(ALICE, &uri, &there), &mut same)
        .unwrap();
    assert_eq!(out, same);
    // One who has left is written out all the same.
    store.deactivate(ALICE, START).unwrap();
    let mut left = Vec::new();
    store
        .space_export_repo(&alice, space(&uri), &mut left)
        .unwrap()
        .unwrap();
    assert_eq!(left, same);
}

/// The names in a folder.
fn names(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// An archive waits in it for as long as a client is slow, and may be somebody's
/// whole repo.
#[test]
fn a_scratch_file_has_no_name_and_outlives_another_opening_of_the_store() {
    let dir = TempDir::new("archive-scratch");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let before = names(&dir);
    let mut both = [store.scratch().unwrap(), store.scratch().unwrap()];
    assert_eq!(names(&dir), before);
    for (n, file) in both.iter_mut().enumerate() {
        file.write_all(&[n as u8; 9_999]).unwrap();
    }
    // What a process that was killed between making one and taking its name
    // away has left is cleared at the next opening, and these are not.
    let left = dir.file(&format!("s.db.import-{:016x}", 7));
    std::fs::write(&left, "left").unwrap();
    Store::open(&dir.file("s.db")).unwrap();
    assert!(!left.exists());
    for (n, file) in both.iter_mut().enumerate() {
        let mut back = Vec::new();
        file.rewind().unwrap();
        file.read_to_end(&mut back).unwrap();
        assert_eq!(back, [n as u8; 9_999]);
    }
}

/// Somebody is told that there is no room, and not that the server is broken.
#[test]
fn a_full_disk_is_told_from_any_other_failure() {
    let io = |kind: io::ErrorKind| Error::Io(kind.into());
    assert!(io(io::ErrorKind::StorageFull).is_full());
    assert!(io(io::ErrorKind::QuotaExceeded).is_full());
    assert!(io(io::ErrorKind::FileTooLarge).is_full());
    assert!(!io(io::ErrorKind::PermissionDenied).is_full());
    assert!(!Error::Busy.is_full());

    let dir = TempDir::new("archive-no-room");
    let conn = Connection::open(dir.file("small.db")).unwrap();
    conn.execute_batch("PRAGMA max_page_count = 4; CREATE TABLE t (b BLOB)")
        .unwrap();
    let full = conn.execute("INSERT INTO t VALUES (zeroblob(100000))", []);
    assert!(Error::from(full.unwrap_err()).is_full());
    let other = conn.execute("INSERT INTO nowhere VALUES (1)", []);
    assert!(!Error::from(other.unwrap_err()).is_full());
}

/// Fails after some bytes, as a full disk does.
struct Full(usize);

impl Write for Full {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| io::Error::from(io::ErrorKind::StorageFull))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn an_archive_that_cannot_be_written_leaves_the_store_as_usable_as_before() {
    let dir = TempDir::new("archive-full");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let alice = account(&store, ALICE, true);
    let uri = uri(FAR, "room");
    let bytes = record("com.example.note", &"x".repeat(100_000), &[]);
    for at in ["com.example.note/a", "com.example.note/b"] {
        store
            .space_write(&alice, space(&uri), &[put(at, &bytes)], START)
            .unwrap();
    }
    let head = store.space_head(&alice, space(&uri)).unwrap().unwrap();
    let meta = meta(ALICE, &uri, &head);
    for room in [0, 150_000] {
        let failed = store.space_archive(&head, &meta, &mut Full(room));
        assert!(matches!(failed, Err(Error::Io(_))), "{failed:?}");
    }
    store
        .space_write(
            &alice,
            space(&uri),
            &[put("com.example.note/c", &bytes)],
            START,
        )
        .unwrap()
        .unwrap();
    assert!(store.space_archive(&head, &meta, &mut Vec::new()).is_err());
}

/// Says that it is over even when a test fails half way, so that the thread
/// that waits to hear it ends too.
struct Over<'a>(&'a AtomicBool);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// One connection writes to the repo without a pause; another writes it out
/// again and again. Each archive's records come to its own digest.
#[test]
fn an_archive_is_of_one_moment_however_the_repo_is_written_to_meanwhile() {
    let dir = TempDir::new("archive-moment");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    account(&store, BOB, true);
    let uri = uri(FAR, "room");
    let pad = "x".repeat(2_000);
    for from in (0..600).step_by(200) {
        let made: Vec<(String, Vec<u8>)> = (from..from + 200)
            .map(|i| {
                let at = format!("com.example.note/{i:04}");
                (
                    at.clone(),
                    record("com.example.note", &format!("{at}{pad}"), &[]),
                )
            })
            .collect();
        let writes: Vec<SpaceWrite<'_>> = made.iter().map(|(at, bytes)| put(at, bytes)).collect();
        store
            .space_write(&alice, space(&uri), &writes, START)
            .unwrap();
    }
    let (stop, commits) = (AtomicBool::new(false), AtomicU64::new(0));
    let mut revs = Vec::new();
    let other = store.another().unwrap();
    std::thread::scope(|scope| {
        let (uri, stop, commits) = (&uri, &stop, &commits);
        let over = Over(stop);
        scope.spawn(move || {
            let mut rng = Rng::new(22);
            while !stop.load(Ordering::Relaxed) {
                let at = format!("com.example.note/{:04}", rng.below(600));
                let bytes = record("com.example.note", &format!("{}", rng.next_u64()), &[]);
                let write = if rng.chance(1, 4) {
                    SpaceWrite::Delete {
                        path: path(&at),
                        or_nothing: true,
                    }
                } else {
                    put(&at, &bytes)
                };
                store
                    .space_write(&alice, space(uri), &[write], START)
                    .unwrap();
                commits.fetch_add(1, Ordering::Relaxed);
            }
        });
        let alice = other.account(ALICE).unwrap().unwrap();
        let mut began = Instant::now();
        // And then until as many were written, however slow the disk is.
        while revs.len() < 25 || commits.load(Ordering::Relaxed) <= 25 {
            if revs.len() < 25 {
                began = Instant::now();
            }
            assert!(began.elapsed() < patience(), "hardly anything is written");
            let mut out = Vec::new();
            let head = other
                .snapshot(|store| {
                    let head = store.space_head(&alice, space(uri))?.unwrap();
                    store.space_archive(&head, &meta(ALICE, uri, &head), &mut out)?;
                    Ok::<_, Error>(head)
                })
                .unwrap();
            let mut hash = SetHash::empty();
            for (at, bytes) in read(&out).1 {
                hash.add(&at, &Cid::of_drisl(&bytes)).unwrap();
            }
            assert_eq!(hash.data(), head.data);
            revs.push(head.rev);
        }
        drop(over);
    });
    let first = revs[0];
    assert!(revs.iter().any(|rev| *rev != first), "nothing was written");
    check_whole(&Connection::open(&db).unwrap());
}
