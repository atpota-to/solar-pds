//! Blobs, and the handle and DID document the owner gives an account.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod old_versions;

use common::{Repo, TempDir, post_with_image};
use solarpds_drisl::Cid;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Account, BlobAdded, BlobError, Error, ImportOptions, Store};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

/// A row of `record_blob`: CID, collection, record key, type and size.
type Reference = (Vec<u8>, String, String, String, Option<i64>);

fn blobs() -> Vec<(Vec<u8>, &'static str)> {
    vec![
        (b"\x89PNG one".to_vec(), "image/png"),
        (vec![0xff; 200_000], "image/jpeg"),
        (b"".to_vec(), "application/octet-stream"),
    ]
}

fn store_with(dir: &TempDir, repo: &Repo) -> (Store, Account) {
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let account = store.account(&repo.did).unwrap().unwrap();
    (store, account)
}

fn stray_files(dir: &TempDir) -> Vec<String> {
    let blobs = dir.file(&format!("s.db.blobs/{DID}"));
    let Ok(entries) = std::fs::read_dir(blobs) else {
        return vec![];
    };
    entries
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.'))
        .collect()
}

#[test]
fn blobs_go_in_once_and_come_out_whole() {
    let dir = TempDir::new("blobs");
    let blobs = blobs();
    let repo = Repo::build_with_blobs(DID, 30, 1, &blobs);
    let (store, account) = store_with(&dir, &repo);
    let mut cids: Vec<Cid> = blobs.iter().map(|(b, _)| Cid::of_raw(b)).collect();
    cids.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));

    // The repo needs them all; none is here yet.
    assert_eq!(store.list_blobs(&account, None, None, 100).unwrap(), cids);
    for cid in &cids {
        assert_eq!(store.blob(&account, cid).unwrap(), None);
    }

    for (bytes, mime) in &blobs {
        let cid = Cid::of_raw(bytes);
        let BlobAdded::Added(info) = store.add_blob(&account, &mut &bytes[..]).unwrap() else {
            panic!("{cid} was already here");
        };
        assert_eq!(
            (info.cid, info.mime.as_str(), info.size),
            (cid, *mime, bytes.len() as u64)
        );
        assert_eq!(std::fs::read(&info.path).unwrap(), *bytes);
        assert_eq!(store.blob(&account, &cid).unwrap(), Some(info.clone()));
        assert_eq!(
            store.add_blob(&account, &mut &bytes[..]).unwrap(),
            BlobAdded::AlreadyHere(info)
        );
    }

    // Bytes no record refers to are refused, and leave nothing behind.
    let stranger = b"not referred to".to_vec();
    match store.add_blob(&account, &mut &stranger[..]) {
        Err(BlobError::NotReferenced(cid)) => assert_eq!(cid, Cid::of_raw(&stranger)),
        other => panic!("{other:?}"),
    }
    assert_eq!(stray_files(&dir), Vec::<String>::new());

    // A page at a time, in order of CID.
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = store.list_blobs(&account, None, after.as_ref(), 2).unwrap();
        if page.is_empty() {
            break;
        }
        after = page.last().copied();
        seen.extend(page);
    }
    assert_eq!(seen, cids);
}

#[test]
fn a_blob_must_be_the_size_its_record_says() {
    let dir = TempDir::new("blob-size");
    let bytes = b"twelve bytes".to_vec();
    let cid = Cid::of_raw(&bytes);
    let mut records = BTreeMap::new();
    let post = post_with_image("wrong", &cid, "image/png", 99);
    records.insert(
        "app.bsky.feed.post/3kaaaaaaaaaaa".to_owned(),
        (Cid::of_drisl(&post), post),
    );
    let repo = Repo::from_records(
        DID,
        records,
        Tid::from_parts(1_700_000_000_000_000, 0).unwrap(),
    );
    let (store, account) = store_with(&dir, &repo);
    match store.add_blob(&account, &mut &bytes[..]) {
        Err(BlobError::WrongSize {
            cid: c,
            expected: 99,
            found: 12,
        }) => assert_eq!(c, cid),
        other => panic!("{other:?}"),
    }
    assert_eq!(store.blob(&account, &cid).unwrap(), None);
    assert_eq!(stray_files(&dir), Vec::<String>::new());
}

/// With a revision, only blobs referred to by records written after it.
#[test]
fn blobs_since_a_revision() {
    let dir = TempDir::new("blobs-since");
    let blobs = blobs();
    let repo = Repo::build_with_blobs(DID, 10, 2, &blobs);
    let (store, account) = store_with(&dir, &repo);
    let head = repo.commit.rev.timestamp_micros();
    let old = Tid::from_parts(head - 1000, 0).unwrap();
    // Every record but the one showing the second blob was written long ago.
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    conn.execute(
        "UPDATE record SET rev = ?1 WHERE rkey != 'blob1'",
        [Tid::from_parts(head - 5000, 0).unwrap().as_u64() as i64],
    )
    .unwrap();
    drop(conn);
    assert_eq!(
        store.list_blobs(&account, Some(old), None, 100).unwrap(),
        vec![Cid::of_raw(&blobs[1].0)]
    );
    assert_eq!(
        store
            .list_blobs(&account, Some(repo.commit.rev), None, 100)
            .unwrap(),
        vec![]
    );
}

#[test]
fn handles_and_did_documents() {
    let dir = TempDir::new("identity");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let other_did = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
    for (did, seed) in [(DID, 1), (other_did, 2)] {
        store
            .import_repo(
                &mut &Repo::build(did, 5, seed).car()[..],
                &ImportOptions::default(),
            )
            .unwrap();
    }
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(account.handle, None);
    assert_eq!(store.did_doc(&account).unwrap(), None);
    assert_eq!(store.account_by_handle("alice.test").unwrap(), None);

    store
        .set_identity(DID, Some("Alice.Test"), b"doc", 1)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(account.handle.as_deref(), Some("alice.test"));
    assert_eq!(
        store.did_doc(&account).unwrap().as_deref(),
        Some(&b"doc"[..])
    );
    for asked in ["alice.test", "ALICE.TEST"] {
        assert_eq!(
            store.account_by_handle(asked).unwrap(),
            Some(account.clone())
        );
    }
    assert_eq!(
        store.accounts_page(None, 10).unwrap()[0].handle.as_deref(),
        Some("alice.test")
    );

    // One account per handle.
    assert!(matches!(
        store.set_identity(other_did, Some("alice.test"), b"x", 1),
        Err(Error::HandleTaken(h)) if h == "alice.test"
    ));
    // Setting it again, or taking it away, is fine.
    store
        .set_identity(DID, Some("alice.test"), b"doc 2", 1)
        .unwrap();
    store.set_identity(DID, None, b"doc 3", 1).unwrap();
    assert_eq!(store.account_by_handle("alice.test").unwrap(), None);
    store
        .set_identity(other_did, Some("alice.test"), b"x", 1)
        .unwrap();
    assert!(matches!(
        store.set_identity("did:plc:cccccccccccccccccccccccc", None, b"x", 1),
        Err(Error::NoSuchAccount)
    ));
}

/// An account that moves in is given its document and made active in one step, or
/// neither: one with a new document that is not active was active here before.
#[test]
fn a_document_and_the_activation_come_together_or_not_at_all() {
    let dir = TempDir::new("identity-active");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let other = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
    for (did, seed) in [(DID, 1), (other, 2)] {
        let car = Repo::build(did, 5, seed).car();
        store
            .import_repo(&mut &car[..], &ImportOptions::default())
            .unwrap();
    }
    store
        .set_identity(other, Some("alice.test"), b"x", 1)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.set_signing_key(DID, &key).unwrap();
    store.set_identity(DID, None, b"old", 1).unwrap();
    store.deactivate(DID, 1).unwrap();
    let is = |store: &Store| {
        let active = store.account_status(&account).unwrap().is_none();
        (store.did_doc(&account).unwrap().unwrap(), active)
    };

    // Somebody else has the name.
    assert!(matches!(
        store.activate_as(DID, Some("alice.test"), b"new", 2),
        Err(Error::HandleTaken(_))
    ));
    assert_eq!(is(&store), (b"old".to_vec(), false));
    // Its head cannot be signed: this is what comes after the document.
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    let head: Vec<u8> = conn
        .query_row(
            "SELECT commit_bytes FROM account WHERE did = ?1",
            [DID],
            |row| row.get(0),
        )
        .unwrap();
    let set = |bytes: &[u8]| {
        conn.execute(
            "UPDATE account SET commit_bytes = ?2 WHERE did = ?1",
            (DID, bytes),
        )
        .unwrap();
    };
    set(b"no commit");
    store
        .activate_as(DID, Some("bob.test"), b"new", 3)
        .unwrap_err();
    assert_eq!(is(&store), (b"old".to_vec(), false));
    set(&head);
    for now in [4, 5] {
        store
            .activate_as(DID, Some("Bob.Test"), b"new", now)
            .unwrap();
        assert_eq!(is(&store), (b"new".to_vec(), true));
    }
    assert!(store.account_by_handle("bob.test").unwrap().is_some());
}

/// A store from before blobs were known finds the references its records
/// already hold when it is upgraded.
#[test]
fn an_upgraded_store_finds_the_blobs_its_records_need() {
    let dir = TempDir::new("blob-upgrade");
    let blobs = blobs();
    let repo = Repo::build_with_blobs(DID, 40, 3, &blobs);
    let (store, account) = store_with(&dir, &repo);
    let want = store.list_blobs(&account, None, None, 100).unwrap();
    assert_eq!(want.len(), 3);
    let rows = |conn: &rusqlite::Connection| -> Vec<Reference> {
        conn.prepare("SELECT cid, collection, rkey, mime, size FROM record_blob ORDER BY 1, 2, 3")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    let before = rows(&conn);
    old_versions::back_to(&conn, 2);
    drop((conn, store));
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    assert_eq!(rows(&conn), before);
    assert_eq!(store.list_blobs(&account, None, None, 100).unwrap(), want);
}

/// A blob stops being served when the last record that refers to it is
/// deleted, and its file goes the next time the store is opened. A scratch
/// file left by a blob that was cut short, by a process that has ended, is
/// cleared then too.
#[test]
fn a_blob_no_record_needs_is_not_served() {
    let dir = TempDir::new("blob-unreferenced");
    let blobs = blobs();
    let repo = Repo::build_with_blobs(DID, 5, 4, &blobs);
    let (store, account) = store_with(&dir, &repo);
    let cid = Cid::of_raw(&blobs[0].0);
    store.add_blob(&account, &mut &blobs[0].0[..]).unwrap();
    assert!(store.blob(&account, &cid).unwrap().is_some());
    let key = solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::K256, &[5; 32]).unwrap();
    store.set_signing_key(DID, &key).unwrap();
    store
        .write(
            DID,
            &[solarpds_store::RecordWrite::Delete {
                collection: "app.bsky.feed.post",
                rkey: "blob0",
            }],
            repo.commit.rev.timestamp_micros() + 1,
        )
        .unwrap();
    assert_eq!(store.blob(&account, &cid).unwrap(), None);
    assert!(
        !store
            .list_blobs(&account, None, None, 100)
            .unwrap()
            .contains(&cid)
    );

    let file = dir.file(&format!("s.db.blobs/{DID}/{cid}"));
    assert!(file.exists());
    // No process can have this number: Linux allows up to 2^22.
    let scratch = dir.file(&format!("s.db.blobs/{DID}/.incoming-4294967295-1"));
    std::fs::write(&scratch, b"half a blob").unwrap();
    drop(store);
    drop(Store::open_existing(&dir.file("s.db")).unwrap());
    assert!(!scratch.exists());
    assert!(!file.exists());
}

/// A blob can come before the record that shows it, as a new post's image
/// does. Until a record refers to it, it is not served; the record must give
/// it the MIME type and size it was taken in with; and one that no record
/// takes up is removed after an hour, file and all.
#[test]
fn a_blob_can_come_before_its_record() {
    use solarpds_repo::{Curve, SigningKey};
    use solarpds_store::{KEEP_UNUSED_MICROS, RecordWrite, WriteError};
    const START: u64 = 1_800_000_000_000_000;
    let dir = TempDir::new("blob-before-record");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[6; 32]).unwrap();
    store.create_account(DID, &key, START).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let post = |rkey: &'static str, record: &'static [u8]| RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey,
        record,
    };
    let leak = |bytes: Vec<u8>| -> &'static [u8] { Box::leak(bytes.into_boxed_slice()) };

    let image = b"\x89PNG a new picture".to_vec();
    let cid = Cid::of_raw(&image);
    let added = store
        .upload_blob(&account, &mut &image[..], "image/png", START)
        .unwrap();
    assert!(
        matches!(&added, BlobAdded::Added(info) if info.mime == "image/png" && info.size == image.len() as u64),
        "{added:?}"
    );
    assert_eq!(store.blob(&account, &cid).unwrap(), None);
    // The record must agree with what was taken in.
    for (mime, size) in [("image/jpeg", image.len()), ("image/png", image.len() + 1)] {
        let record = leak(post_with_image("x", &cid, mime, size));
        let refused = store.write(DID, &[post("wrong", record)], START + 1);
        assert!(
            matches!(&refused, Err(WriteError::BlobDiffers(0, c, _)) if *c == cid),
            "{refused:?}"
        );
    }
    let record = leak(post_with_image("look", &cid, "image/png", image.len()));
    store
        .write(DID, &[post("look", record)], START + 2)
        .unwrap();
    let info = store.blob(&account, &cid).unwrap().unwrap();
    assert_eq!(
        (info.mime.as_str(), info.size),
        ("image/png", image.len() as u64)
    );
    // Referred to, it stays however long ago it came.
    assert_eq!(
        store
            .clear_unused_blobs(START + 10 * KEEP_UNUSED_MICROS)
            .unwrap(),
        0
    );

    // Another that no record takes up: kept for the hour, then gone.
    let unused = b"never posted".to_vec();
    let unused_cid = Cid::of_raw(&unused);
    store
        .upload_blob(&account, &mut &unused[..], "image/png", START)
        .unwrap();
    let file = dir.file(&format!("s.db.blobs/{DID}/{unused_cid}"));
    assert!(file.exists());
    assert_eq!(
        store
            .clear_unused_blobs(START + KEEP_UNUSED_MICROS - 1)
            .unwrap(),
        0
    );
    // Taking it in again starts the hour again.
    store
        .upload_blob(
            &account,
            &mut &unused[..],
            "image/png",
            START + KEEP_UNUSED_MICROS / 2,
        )
        .unwrap();
    assert_eq!(
        store
            .clear_unused_blobs(START + KEEP_UNUSED_MICROS + 1)
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .clear_unused_blobs(START + 2 * KEEP_UNUSED_MICROS)
            .unwrap(),
        1
    );
    assert!(!file.exists());
    let late = leak(post_with_image(
        "late",
        &unused_cid,
        "image/png",
        unused.len(),
    ));
    assert!(matches!(
        store.write(DID, &[post("late", late)], START + 3),
        Err(WriteError::BlobNotFound(0, c)) if c == unused_cid
    ));
    // Without a MIME type, a blob no record refers to is not taken.
    assert!(matches!(
        store.add_blob(&account, &mut &b"no type"[..]),
        Err(BlobError::NotReferenced(_))
    ));
}

/// What a file is can be asked of its first bytes, also when they came one at a time.
#[test]
fn an_upload_knows_how_it_begins() {
    let dir = TempDir::new("blob-begins");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::P256, &[7; 32]).unwrap();
    let did = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
    store
        .create_account(did, &key, 1_800_000_000_000_000)
        .unwrap();
    let account = store.account(did).unwrap().unwrap();
    let file: Vec<u8> = (0..100).collect();
    let mut intake = store.begin_blob(&account).unwrap();
    assert_eq!(intake.start(), b"");
    for piece in file.chunks(1) {
        intake.take(&mut &piece[..]).unwrap();
    }
    assert_eq!(intake.start(), &file[..64]);
    let mut at_once = store.begin_blob(&account).unwrap();
    at_once.take(&mut &file[..]).unwrap();
    assert_eq!(at_once.start(), &file[..64]);
}
