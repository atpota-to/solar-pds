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
    BlobAdded, BlobError, Error, KEEP_UNUSED_MICROS, PowerState, RecordWrite, Store, Upload,
};
use space_support::{ALICE, BOB, START, account};
use std::path::Path;

const IMAGE: &[u8] = b"a picture, as far as anybody here knows";
const SIZE: u64 = IMAGE.len() as u64;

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

/// The type and size that are kept of a blob that is here, and when it came if
/// nothing needed it then.
fn row(db: &Path, cid: &Cid) -> (String, u64, Option<i64>) {
    Connection::open(db)
        .unwrap()
        .query_row(
            "SELECT mime, size, added FROM blob WHERE cid = ?1",
            [cid.as_bytes().as_slice()],
            |row| {
                let size: i64 = row.get(1)?;
                Ok((row.get(0)?, size.unsigned_abs(), row.get(2)?))
            },
        )
        .unwrap()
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
    // Nobody has checked the size that a record in a space gives, and the
    // bytes are what was asked for whatever it is.
    hold(&db, alice.id, &cid, "space", "image/webp", Some(7));
    match store.add_blob(&alice, &mut &IMAGE[..]).unwrap() {
        BlobAdded::Added(info) => {
            assert_eq!((info.mime.as_str(), info.size), ("image/webp", SIZE));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(row(&db, &cid), ("image/webp".into(), SIZE, None));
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

/// What an app says in a space of a file that is not here yet does not decide
/// what another app can upload.
#[test]
fn an_upload_is_what_it_says_and_not_what_a_hold_says() {
    // What the hold says, what the upload says, and what comes of it. An upload
    // that says nothing is what the hold says: a picture that is copied without
    // its type has to go on fitting the record that shows it.
    let bytes = "application/octet-stream";
    for (n, held, size, said, kept) in [
        (1, "image/png", Some(7), "image/png", "image/png"),
        (2, "text/html", None, "image/png", "image/png"),
        (3, "image/png", None, bytes, "image/png"),
        (4, "image/png", Some(-1), "*/*", "image/png"),
        (5, bytes, None, bytes, bytes),
    ] {
        let dir = TempDir::new(&format!("space-hold-says-{n}"));
        let db = dir.file("s.db");
        let store = Store::open(&db).unwrap();
        let alice = account(&store, ALICE, false);
        let cid = Cid::of_raw(IMAGE);
        hold(&db, alice.id, &cid, "space", held, size);
        match store
            .upload_blob(&alice, &mut &IMAGE[..], said, START)
            .unwrap()
        {
            BlobAdded::Added(info) => {
                assert_eq!((info.mime.as_str(), info.size), (kept, SIZE), "{n}");
            }
            other => panic!("{other:?}"),
        }
        // Needed, so that it has no hour to be taken up in.
        assert_eq!(row(&db, &cid), (kept.into(), SIZE, None), "{n}");
        // A public record that gives the type it has now is taken.
        let post = post_with_image("shown", &cid, kept, IMAGE.len());
        let write = RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: "one",
            record: &post,
        };
        store.write(ALICE, &[write], START).unwrap();
    }
}

/// Whoever takes an upload in may find that it is something else than it was called. That
/// counts for more than a hold as well, but not where the app that sends the file calls it
/// what the hold does, or nothing: the record could not be saved again.
#[test]
fn a_file_that_is_called_what_the_hold_calls_it_stays_that() {
    // What the hold says, what the upload says, and what comes of a GIF.
    for (n, held, said, kept) in [
        (1, "image/jpeg", "image/jpeg", "image/jpeg"),
        (2, "image/jpeg", "application/octet-stream", "image/jpeg"),
        (3, "image/jpeg", "*/*", "image/jpeg"),
        (4, "image/jpeg", "image/png", "image/gif"),
        (5, "text/html", "image/png", "image/gif"),
        (
            6,
            "text/html",
            "application/x-www-form-urlencoded",
            "image/gif",
        ),
    ] {
        let dir = TempDir::new(&format!("space-hold-called-{n}"));
        let db = dir.file("s.db");
        let store = Store::open(&db).unwrap();
        let alice = account(&store, ALICE, false);
        let cid = Cid::of_raw(IMAGE);
        hold(&db, alice.id, &cid, "space", held, None);
        let mut intake = store.begin_blob(&alice).unwrap();
        intake.take(&mut &IMAGE[..]).unwrap();
        let upload = Upload {
            said,
            mime: "image/gif",
            now: i64::try_from(START).unwrap(),
        };
        store.finish_blob(&alice, intake, Some(upload)).unwrap();
        assert_eq!(row(&db, &cid), (kept.into(), SIZE, None), "{n}");
    }
}

/// The type a file has here is what the records that show it are held to, so
/// that nobody changes it under them, and whoever uploads it is told what it is.
#[test]
fn a_blob_that_is_here_stays_what_it_is() {
    let dir = TempDir::new("space-hold-stays");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let cid = Cid::of_raw(IMAGE);
    store
        .upload_blob(&alice, &mut &IMAGE[..], "text/html", START)
        .unwrap();
    // The hold is of another type than the blob, as when its record came first
    // and whoever brought the blob knew better.
    hold(&db, alice.id, &cid, "space", "image/webp", Some(7));
    let before = row(&db, &cid);
    match store
        .upload_blob(&alice, &mut &IMAGE[..], "image/png", START + 1)
        .unwrap()
    {
        BlobAdded::AlreadyHere(info) => {
            assert_eq!((info.mime.as_str(), info.size), ("text/html", SIZE));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(row(&db, &cid), before);
}

/// It is a hold's word alone that is passed over.
#[test]
fn a_public_record_with_a_wrong_size_still_refuses() {
    let dir = TempDir::new("space-hold-public-size");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, false);
    let cid = Cid::of_raw(IMAGE);
    let size = i64::try_from(SIZE).unwrap();
    hold(&db, alice.id, &cid, "space", "image/png", Some(size));
    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO record_blob (account, cid, collection, rkey, mime, size)
             VALUES (?1, ?2, 'zz.last.record', 'r', 'image/gif', 7)",
            (alice.id, cid.as_bytes().as_slice()),
        )
        .unwrap();
    for done in [
        store.add_blob(&alice, &mut &IMAGE[..]),
        store.upload_blob(&alice, &mut &IMAGE[..], "image/png", START),
    ] {
        assert!(
            matches!(done, Err(BlobError::WrongSize { expected: 7, .. })),
            "{done:?}"
        );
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
            let refused = Store::open(&db).unwrap_err();
            assert!(refused.to_string().contains(name), "{refused}");
            match refused {
                Error::NewerSchema {
                    module,
                    found,
                    supported: known,
                } => assert_eq!(
                    (module.as_deref(), found, known),
                    (Some(name), version, supported)
                ),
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
    assert_eq!((version, triggers), (16, 1));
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
