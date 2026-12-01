//! Blobs, and the handle and DID document the owner gives an account.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir, post_with_image};
use solarpds_drisl::Cid;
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

    store.set_identity(DID, Some("Alice.Test"), b"doc").unwrap();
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
        store.set_identity(other_did, Some("alice.test"), b"x"),
        Err(Error::HandleTaken(h)) if h == "alice.test"
    ));
    // Setting it again, or taking it away, is fine.
    store
        .set_identity(DID, Some("alice.test"), b"doc 2")
        .unwrap();
    store.set_identity(DID, None, b"doc 3").unwrap();
    assert_eq!(store.account_by_handle("alice.test").unwrap(), None);
    store
        .set_identity(other_did, Some("alice.test"), b"x")
        .unwrap();
    assert!(matches!(
        store.set_identity("did:plc:cccccccccccccccccccccccc", None, b"x"),
        Err(Error::NoSuchAccount)
    ));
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
    conn.execute_batch(
        "DROP TABLE event; ALTER TABLE account DROP COLUMN signing_key;
         DROP TABLE record_blob; DROP TABLE blob; DROP INDEX account_by_handle;
         ALTER TABLE account DROP COLUMN handle; ALTER TABLE account DROP COLUMN did_doc;
         PRAGMA user_version = 2;",
    )
    .unwrap();
    drop((conn, store));
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    assert_eq!(rows(&conn), before);
    assert_eq!(store.list_blobs(&account, None, None, 100).unwrap(), want);
}

/// A blob stops being served when the last record that refers to it is
/// deleted, and a scratch file left by a blob that was cut short is cleared
/// when the store is next opened.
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

    let scratch = dir.file(&format!("s.db.blobs/{DID}/.incoming-1-1"));
    std::fs::write(&scratch, b"half a blob").unwrap();
    drop(store);
    drop(Store::open_existing(&dir.file("s.db")).unwrap());
    assert!(!scratch.exists());
}
