//! What the store has for its modules: the versions of their tables, holds on
//! blobs, and keys besides the signing key.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod old_versions;
mod space_support;

use common::{TempDir, post_with_image};
use rusqlite::Connection;
use solarpds_drisl::Cid;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{
    BlobAdded, BlobError, Error, KEEP_UNUSED_MICROS, PowerState, RecordWrite, Store,
};
use space_support::{ALICE, BOB, START, account};
use std::path::Path;

const IMAGE: &[u8] = b"a picture, as far as anybody here knows";

/// How a version 11 server lets one unused blob go.
const OLD_DELETE: &str =
    "DELETE FROM blob WHERE account = ?1 AND cid = ?2 AND (added IS NULL OR added < ?3)
     AND NOT EXISTS (SELECT 1 FROM record_blob r WHERE r.account = ?1 AND r.cid = ?2)";

fn hold(db: &Path, account: i64, cid: &Cid, module: &str, mime: &str, size: Option<i64>) {
    Connection::open(db)
        .unwrap()
        .execute(
            "INSERT INTO blob_hold (account, cid, module, mime, size) VALUES (?1, ?2, ?3, ?4, ?5)",
            (account, cid.as_bytes().as_slice(), module, mime, size),
        )
        .unwrap();
}

fn let_go(db: &Path, module: &str) {
    Connection::open(db)
        .unwrap()
        .execute("DELETE FROM blob_hold WHERE module = ?1", [module])
        .unwrap();
}

#[test]
fn a_held_blob_outlives_its_hour_and_goes_when_the_last_hold_does() {
    let dir = TempDir::new("space-hold");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let bob = account(&store, BOB, false);
    let cid = Cid::of_raw(IMAGE);
    for who in [&alice, &bob] {
        store
            .upload_blob(who, &mut &IMAGE[..], "image/png", START)
            .unwrap();
    }
    hold(&db, alice.id, &cid, "space", "image/png", None);
    hold(&db, alice.id, &cid, "other", "image/png", None);
    let file = |did: &str| dir.file(&format!("s.db.blobs/{did}/{cid}"));
    let late = START + 5 * KEEP_UNUSED_MICROS;

    // Only what nobody holds counts as unused, and only that goes: a hold is
    // one account's.
    assert_eq!(store.unused_blob_bytes(&alice).unwrap(), 0);
    assert_eq!(store.unused_blob_bytes(&bob).unwrap(), IMAGE.len() as u64);
    assert_eq!(store.clear_unused_blobs(late).unwrap(), 1);
    assert!(file(ALICE).exists());
    assert!(!file(BOB).exists());

    let_go(&db, "other");
    assert_eq!(store.clear_unused_blobs(late).unwrap(), 0);
    let_go(&db, "space");
    assert_eq!(store.clear_unused_blobs(late).unwrap(), 1);
    assert!(!file(ALICE).exists());
}

#[test]
fn a_hold_does_not_make_a_blob_public() {
    let dir = TempDir::new("space-hold-public");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let here = Cid::of_raw(IMAGE);
    let away = Cid::of_raw(b"not here");
    store
        .upload_blob(&alice, &mut &IMAGE[..], "image/png", START)
        .unwrap();
    hold(&db, alice.id, &here, "space", "image/png", None);
    hold(&db, alice.id, &away, "space", "image/png", None);
    assert_eq!(store.blob(&alice, &here).unwrap(), None);
    assert!(store.list_blobs(&alice, None, None, 10).unwrap().is_empty());
    assert_eq!(store.missing_blobs(&alice).unwrap(), []);
    assert_eq!(store.referenced_blob_count(&alice).unwrap(), 0);
}

#[test]
fn a_blob_only_a_hold_names_is_taken_in_as_the_hold_says() {
    let dir = TempDir::new("space-hold-intake");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let cid = Cid::of_raw(IMAGE);
    // Named by nobody, it is not taken in without a type.
    assert!(matches!(
        store.add_blob(&alice, &mut &IMAGE[..]),
        Err(BlobError::NotReferenced(c)) if c == cid
    ));
    hold(&db, alice.id, &cid, "space", "image/webp", Some(7));
    assert!(matches!(
        store.add_blob(&alice, &mut &IMAGE[..]),
        Err(BlobError::WrongSize { expected: 7, .. })
    ));
    let_go(&db, "space");
    let size = i64::try_from(IMAGE.len()).unwrap();
    hold(&db, alice.id, &cid, "space", "image/webp", Some(size));
    match store.add_blob(&alice, &mut &IMAGE[..]).unwrap() {
        BlobAdded::Added(info) => assert_eq!(info.mime, "image/webp"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        store.add_blob(&alice, &mut &IMAGE[..]).unwrap(),
        BlobAdded::AlreadyHere(_)
    ));
    // A public record's word comes before a hold's.
    let other = b"another picture".to_vec();
    let cid = Cid::of_raw(&other);
    hold(&db, alice.id, &cid, "space", "image/webp", None);
    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO record_blob (account, cid, collection, rkey, mime, size)
             VALUES (?1, ?2, 'zz.last.record', 'r', 'image/gif', NULL)",
            (alice.id, cid.as_bytes().as_slice()),
        )
        .unwrap();
    match store.add_blob(&alice, &mut &other[..]).unwrap() {
        BlobAdded::Added(info) => assert_eq!(info.mime, "image/gif"),
        other => panic!("{other:?}"),
    }
}

/// A server of version 11 may be running on the file that this program's
/// command line has just upgraded. It looks at the version only when it opens
/// it.
#[test]
fn the_older_programs_statement_does_not_let_a_held_blob_go() {
    let dir = TempDir::new("space-hold-old");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let cid = Cid::of_raw(IMAGE);
    store
        .upload_blob(&alice, &mut &IMAGE[..], "image/png", START)
        .unwrap();
    hold(&db, alice.id, &cid, "space", "image/png", None);
    let old = Connection::open(&db).unwrap();
    let args = (alice.id, cid.as_bytes().as_slice(), i64::MAX);
    // It removes the file only if a row went.
    assert_eq!(old.execute(OLD_DELETE, args).unwrap(), 0);
    assert_eq!(
        old.query_row("SELECT count(*) FROM blob", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    let_go(&db, "space");
    assert_eq!(old.execute(OLD_DELETE, args).unwrap(), 1);
}

#[test]
fn a_held_blob_can_still_be_taken_in_again() {
    let dir = TempDir::new("space-hold-again");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let cid = Cid::of_raw(IMAGE);
    store
        .upload_blob(&alice, &mut &IMAGE[..], "image/png", START)
        .unwrap();
    hold(&db, alice.id, &cid, "space", "image/png", None);
    // A file that went missing is put back by the same upload, held or not.
    std::fs::remove_file(dir.file(&format!("s.db.blobs/{ALICE}/{cid}"))).unwrap();
    store
        .upload_blob(&alice, &mut &IMAGE[..], "image/png", START + 1)
        .unwrap();
    let post = post_with_image("now public", &cid, "image/png", IMAGE.len());
    store
        .write(
            ALICE,
            &[RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey: "now",
                record: &post,
            }],
            START + 2,
        )
        .unwrap();
    assert!(store.blob(&alice, &cid).unwrap().is_some());
}

#[test]
fn waking_does_not_count_a_held_blob_among_those_it_renews() {
    let dir = TempDir::new("space-hold-wake");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let cid = Cid::of_raw(IMAGE);
    store
        .upload_blob(&alice, &mut &IMAGE[..], "image/png", START)
        .unwrap();
    hold(&db, alice.id, &cid, "space", "image/png", None);
    store.renew_unused_uploads(START + 99).unwrap();
    let added: i64 = Connection::open(&db)
        .unwrap()
        .query_row("SELECT added FROM blob", [], |r| r.get(0))
        .unwrap();
    assert_eq!(added, i64::try_from(START).unwrap());
}

/// Everything in the folder, by name and bytes.
fn files(dir: &TempDir) -> Vec<(String, Vec<u8>)> {
    let mut all: Vec<_> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| {
            (
                entry.file_name().into_string().unwrap(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    all.sort();
    all
}

#[test]
fn a_store_with_a_module_nobody_here_knows_is_refused_and_left_as_it_was() {
    for (name, version, supported) in [("calendar", 1, 0), ("space", 2, 1), ("two words", 3, 0)] {
        let dir = TempDir::new("space-module");
        let db = dir.file("s.db");
        account(&Store::open(&db).unwrap(), ALICE, false);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO module (name, version) VALUES (?1, ?2)",
                (name, version),
            )
            .unwrap();
            conn.pragma_update(None, "journal_mode", "delete").unwrap();
        }
        let before = files(&dir);
        for _ in 0..2 {
            match Store::open(&db) {
                Err(
                    e @ Error::NewerSchema {
                        module: Some(_), ..
                    },
                ) => {
                    let Error::NewerSchema {
                        module: Some(ref found_name),
                        found,
                        supported: known,
                    } = e
                    else {
                        unreachable!()
                    };
                    assert_eq!(
                        (found_name.as_str(), found, known),
                        (name, version, supported)
                    );
                    assert!(e.to_string().contains(name), "{e}");
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(files(&dir), before, "{name}");
    }
}

#[test]
fn a_store_of_version_11_is_opened_and_its_blobs_and_accounts_are_as_they_were() {
    let dir = TempDir::new("space-from-11");
    let db = dir.file("s.db");
    let cid = Cid::of_raw(IMAGE);
    {
        let store = Store::open(&db).unwrap();
        let alice = account(&store, ALICE, false);
        store
            .upload_blob(&alice, &mut &IMAGE[..], "image/png", START)
            .unwrap();
        let post = post_with_image("kept", &cid, "image/png", IMAGE.len());
        store
            .write(
                ALICE,
                &[RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: "kept",
                    record: &post,
                }],
                START + 1,
            )
            .unwrap();
        let conn = Connection::open(&db).unwrap();
        old_versions::back_to(&conn, 11);
        let left: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_schema
                 WHERE name IN ('module', 'blob_hold', 'account_key', 'blob_is_held')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }
    let store = Store::open_existing(&db).unwrap();
    let alice = store.account(ALICE).unwrap().unwrap();
    assert!(store.blob(&alice, &cid).unwrap().is_some());
    assert_eq!(store.kem_key(&alice).unwrap(), None);
    assert!(!store.spaces_on(&alice).unwrap());
    store.set_kem_key(&alice, &[7; 32]).unwrap();
    assert_eq!(store.kem_key(&alice).unwrap(), Some([7; 32]));
    // Nobody has used a space, so there are no tables for them.
    assert!(!store.has_spaces().unwrap());
    let conn = Connection::open(&db).unwrap();
    let (version, triggers): (i64, i64) = (
        conn.query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap(),
        conn.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'trigger' AND name = 'blob_is_held'",
            [],
            |r| r.get(0),
        )
        .unwrap(),
    );
    assert_eq!((version, triggers), (12, 1));
}

/// An operation in the PLC directory cannot be taken back, so both keys it
/// named are kept, and nothing else can be written.
#[test]
fn a_published_account_keeps_both_its_keys_while_writes_are_closed() {
    let dir = TempDir::new("space-published");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    store
        .set_power(PowerState::WindingDown, None, START)
        .unwrap();
    let alice = account(&store, ALICE, true);
    assert!(store.kem_key(&alice).unwrap().is_some());
    assert!(store.spaces_on(&alice).unwrap());
    assert!(matches!(
        store.set_kem_key(&alice, &[7; 32]),
        Err(Error::WritesClosed)
    ));
    assert_ne!(store.kem_key(&alice).unwrap(), Some([7; 32]));
}

#[test]
fn a_published_account_with_a_key_that_is_none_is_not_made_at_all() {
    let dir = TempDir::new("space-published-bad");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let signing = SigningKey::from_bytes(Curve::K256, &[3; 32]).unwrap();
    let made = store.keep_published_account(ALICE, &signing, Some(&[0xff; 32]), None, b"", START);
    assert!(made.is_err());
    assert_eq!(store.account(ALICE).unwrap(), None);
}

#[test]
fn a_store_without_spaces_has_no_newest_revision_of_one() {
    let dir = TempDir::new("space-newest-none");
    let store = Store::open(&dir.file("s.db")).unwrap();
    account(&store, ALICE, false);
    assert_eq!(store.space_newest_micros().unwrap(), None);
}
