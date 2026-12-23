//! Emptying a repo in a space, and clearing away rows that are nobody's.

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
use solarpds_space::SetHash;
use solarpds_store::space::{Outcome, SpaceError, SpaceWrite};
use solarpds_store::{Account, KEEP_UNUSED_MICROS, Store};
use solarpds_syntax::Nsid;
use space_support::{
    ALICE, BOB, FAR, START, account, check_whole, host, make_tables, number, on_disk, put, record,
    space, uri,
};
use std::cell::RefCell;
use std::path::PathBuf;

const HOUR: u64 = 60 * 60 * 1_000_000;
const MEMBERS: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;

struct World {
    dir: TempDir,
    db: PathBuf,
    store: Store,
    alice: Account,
    bob: Account,
    conn: Connection,
}

fn world(name: &str) -> World {
    let dir = TempDir::new(name);
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let bob = account(&store, BOB, true);
    make_tables(&store, &alice);
    let conn = Connection::open(&db).unwrap();
    World {
        dir,
        db,
        store,
        alice,
        bob,
        conn,
    }
}

impl World {
    fn put(&self, who: &Account, uri: &str, paths: &[&str]) {
        for chunk in paths.chunks(200) {
            let records: Vec<Vec<u8>> = chunk
                .iter()
                .map(|at| record(at.split_once('/').unwrap().0, at, &[]))
                .collect();
            let writes: Vec<SpaceWrite<'_>> = chunk
                .iter()
                .zip(&records)
                .map(|(at, record)| put(at, record))
                .collect();
            self.store
                .space_write(who, space(uri), &writes, START)
                .unwrap()
                .unwrap();
        }
    }

    /// Puts a record in the tables that no client may write, and makes the
    /// repo's digest right again.
    fn publish(&self, did: &str, uri: &str, collection: &str, rkey: &str) {
        let bytes = record(collection, rkey, &[]);
        let cid = Cid::of_drisl(&bytes);
        let at = format!("{collection}/{rkey}");
        let rows: i64 = self
            .conn
            .query_row(
                "SELECT r.rows FROM space_repo r JOIN space s ON s.id = r.space
                 JOIN account a ON a.id = r.account WHERE s.uri = ?1 AND a.did = ?2",
                (uri, did),
                |r| r.get(0),
            )
            .unwrap();
        let state: Vec<u8> = self
            .conn
            .query_row(
                "SELECT state FROM space_state WHERE repo = ?1",
                [rows],
                |r| r.get(0),
            )
            .unwrap();
        let mut hash = SetHash::from_bytes(&state).unwrap();
        hash.add(&at, &cid).unwrap();
        self.conn
            .execute(
                "INSERT INTO space_record (repo, path, cid, bytes) VALUES (?1, ?2, ?3, ?4)",
                (rows, &at, cid.as_bytes().as_slice(), &bytes),
            )
            .unwrap();
        self.conn
            .execute(
                "UPDATE space_state SET state = ?2 WHERE repo = ?1",
                (rows, hash.as_bytes().as_slice()),
            )
            .unwrap();
        self.conn
            .execute(
                "UPDATE space_repo SET data = ?2 WHERE rows = ?1",
                (rows, hash.data().as_slice()),
            )
            .unwrap();
    }

    fn count(&self, table: &str) -> i64 {
        self.conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
}

#[test]
fn each_collection_is_asked_about_once_and_one_refusal_refuses_all() {
    let w = world("clear-asks");
    let far = uri(FAR, "one");
    let paths = [
        "com.example.note/a",
        "com.example.note/b",
        // `-` comes before `/`, so this one lies before the first by path.
        "com.example.note-taking.item/a",
        "com.example.notes/a",
    ];
    w.put(&w.alice, &far, &paths);
    let before = on_disk(&w.conn, ALICE, &far).unwrap();
    let asked = RefCell::new(Vec::new());
    let may = |collection: Nsid<'_>| {
        asked.borrow_mut().push(collection.as_str().to_owned());
        collection.as_str() != "com.example.notes"
    };
    match w.store.space_clear(&w.alice, space(&far), &may, START) {
        Err(e @ SpaceError::NotAllowed(_)) => {
            assert!(e.to_string().contains("com.example.notes"), "{e}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(on_disk(&w.conn, ALICE, &far).unwrap(), before);
    asked.borrow_mut().clear();
    let all = |collection: Nsid<'_>| {
        asked.borrow_mut().push(collection.as_str().to_owned());
        true
    };
    w.store
        .space_clear(&w.alice, space(&far), &all, START)
        .unwrap()
        .unwrap();
    assert_eq!(
        *asked.borrow(),
        [
            "com.example.note-taking.item",
            "com.example.note",
            "com.example.notes"
        ]
    );
}

#[test]
fn an_emptied_repo_has_no_log_and_goes_on_from_a_later_revision() {
    let w = world("clear-log");
    let far = uri(FAR, "one");
    w.put(&w.alice, &far, &["com.example.note/a"]);
    let owed = w.store.space_owed(10).unwrap();
    for owed in &owed {
        w.store.space_outcome(owed, Outcome::Told, START).unwrap();
    }
    w.put(&w.alice, &far, &["com.example.note/b"]);
    let last = on_disk(&w.conn, ALICE, &far).unwrap().rev;
    let owed = w.store.space_owed(10).unwrap();
    w.store
        .space_outcome(&owed[0], Outcome::Told, START)
        .unwrap();

    let done = w
        .store
        .space_clear(&w.alice, space(&far), &|_| true, START)
        .unwrap()
        .unwrap();
    let after = on_disk(&w.conn, ALICE, &far).unwrap();
    assert!(after.records.is_empty() && after.ops.is_empty());
    assert_eq!(after.rev, number(done.rev));
    assert_eq!(after.floor, Some(number(done.rev)));
    // What the host had taken is written with it, as with any commit, and the
    // new head is owed.
    assert_eq!(after.told, Some(last));
    assert_eq!(w.store.space_owed(10).unwrap().len(), 1);
    assert!(!done.told);
    // Again, there is nothing to delete.
    assert_eq!(
        w.store
            .space_clear(&w.alice, space(&far), &|_| true, START)
            .unwrap(),
        None
    );
    assert_eq!(on_disk(&w.conn, ALICE, &far).unwrap(), after);

    w.put(&w.alice, &far, &["com.example.note/c"]);
    let next = on_disk(&w.conn, ALICE, &far).unwrap();
    assert_eq!((next.ops.len(), next.floor), (1, after.floor));
    assert!(next.rev > after.rev);
    check_whole(&w.conn);
}

/// They say what holds for the space, and go when that does.
#[test]
fn what_the_authority_has_published_stays_in_its_own_repo_and_in_no_other() {
    let w = world("clear-published");
    let own = uri(ALICE, "own");
    host(&w.db, &w.alice, &own, MEMBERS);
    for who in [&w.alice, &w.bob] {
        w.put(who, &own, &["com.example.note/a", "zz.example.note/a"]);
        w.publish(&who.did, &own, "com.atproto.space.policy", "self");
        w.publish(&who.did, &own, "com.atproto.memberspace.member", BOB);
        w.publish(&who.did, &own, "com.atproto.memberspace.member", FAR);
    }
    let asked = RefCell::new(0);
    let done = w
        .store
        .space_clear(
            &w.alice,
            space(&own),
            &|collection| {
                *asked.borrow_mut() += 1;
                collection.as_str().ends_with("note")
            },
            START,
        )
        .unwrap()
        .unwrap();
    assert_eq!(*asked.borrow(), 2);
    assert!(done.told && done.step.is_some());
    // Its digest is checked against its records.
    let left = on_disk(&w.conn, ALICE, &own).unwrap();
    let paths: Vec<&str> = left.records.keys().map(String::as_str).collect();
    assert_eq!(
        paths,
        [
            &format!("com.atproto.memberspace.member/{BOB}")[..],
            &format!("com.atproto.memberspace.member/{FAR}"),
            "com.atproto.space.policy/self",
        ]
    );
    // With only those there is nothing to delete.
    assert_eq!(
        w.store
            .space_clear(&w.alice, space(&own), &|_| true, START)
            .unwrap(),
        None
    );
    w.store
        .space_clear(&w.bob, space(&own), &|_| true, START)
        .unwrap()
        .unwrap();
    assert!(on_disk(&w.conn, BOB, &own).unwrap().records.is_empty());
    assert_eq!(w.count("space_spare"), 0);
    check_whole(&w.conn);
}

/// Emptying a large repo is one short transaction, and the rows go in others,
/// of which there is a bound: here some are left for later.
#[test]
fn a_large_repo_is_empty_at_once_and_its_rows_go_bit_by_bit() {
    let w = world("clear-large");
    let far = uri(FAR, "one");
    let other = uri(FAR, "other");
    let paths: Vec<String> = (0..4_600)
        .map(|n| format!("com.example.note/{n}"))
        .collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    w.put(&w.alice, &far, &paths);
    // The last of its records by path names a picture.
    let picture = b"a picture".to_vec();
    let cid = Cid::of_raw(&picture);
    w.store
        .upload_blob(&w.alice, &mut &picture[..], "image/png", START)
        .unwrap();
    let shown = record("com.example.zoo", "z", &[(cid, "image/png", picture.len())]);
    w.store
        .space_write(
            &w.alice,
            space(&far),
            &[put("com.example.zoo/z", &shown)],
            START,
        )
        .unwrap();
    let kept = w.count("space_record");

    w.store
        .space_clear(&w.alice, space(&far), &|_| true, START)
        .unwrap()
        .unwrap();
    assert!(on_disk(&w.conn, ALICE, &far).unwrap().records.is_empty());
    let left = w.count("space_record");
    assert_eq!(kept - left, 8 * 500, "what one clearing does at most");
    assert_eq!(w.count("space_spare"), 1);
    // The picture is held for as long as a row names it.
    assert_eq!(w.count("blob_hold"), 1);
    assert_eq!(
        w.store
            .clear_unused_blobs(START + 9 * KEEP_UNUSED_MICROS)
            .unwrap(),
        0
    );
    check_whole(&w.conn);

    // A write takes a few along, whichever repo it is to.
    w.put(&w.alice, &other, &["com.example.note/a"]);
    assert_eq!(w.count("space_record"), left + 1 - 64);
    check_whole(&w.conn);

    // And opening the store does as much again each time, until the records,
    // the log, the links and the number itself are gone.
    drop(w.store);
    let count = |table: &str| -> i64 {
        w.conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    let file = w.dir.file(&format!("s.db.blobs/{ALICE}/{cid}"));
    Store::open_existing(&w.db).unwrap();
    assert_eq!((count("space_spare"), count("space_record")), (1, 2));
    assert_eq!(count("blob_hold"), 1);
    Store::open_existing(&w.db).unwrap();
    assert_eq!((count("space_spare"), count("space_record")), (0, 2));
    assert_eq!((count("space_op"), count("space_record_blob")), (2, 0));
    assert_eq!(count("blob_hold"), 0);
    assert!(file.exists());
    check_whole(&w.conn);
    // Then the picture goes like any that nobody has.
    Store::open_existing(&w.db).unwrap();
    assert!(!file.exists());
}

/// An import writes under a number that is no repo's. Nobody clears that away
/// from under it, and what a crash leaves of it goes after an hour.
#[test]
fn rows_being_written_are_left_alone_until_nobody_has_been_at_them_for_an_hour() {
    let real = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros(),
    )
    .unwrap();
    for (since, stays) in [
        (real, true),
        (real - HOUR + 60_000_000, true),
        (real + HOUR - 60_000_000, true),
        (real - HOUR - 60_000_000, false),
        // From before the clock was put right.
        (real + 2 * HOUR, false),
    ] {
        let w = world("clear-staging");
        let bytes = record("com.example.note", "n", &[]);
        w.conn
            .execute(
                "INSERT INTO space_spare (rows, account, since) VALUES (77, ?1, ?2)",
                (w.alice.id, i64::try_from(since).unwrap()),
            )
            .unwrap();
        w.conn
            .execute(
                "INSERT INTO space_record (repo, path, cid, bytes) VALUES (77, 'a.b.c/d', ?1, ?2)",
                (Cid::of_drisl(&bytes).as_bytes().as_slice(), &bytes),
            )
            .unwrap();
        Store::open_existing(&w.db).unwrap();
        assert_eq!(w.count("space_spare"), i64::from(stays), "{since}");
        assert_eq!(w.count("space_record"), 1 + i64::from(stays));
        // A number is never used twice, so an import that comes back to one
        // that was cleared cannot find another's rows under it.
        w.put(&w.bob, &uri(FAR, "one"), &["com.example.note/a"]);
        let rows = on_disk(&w.conn, BOB, &uri(FAR, "one")).unwrap().rows;
        assert!(rows > 77, "{rows}");
    }
}
