//! What was taken out of the store is off the disk too, as far as `docs/store.md`
//! says: keys that were replaced or given up, and records that were deleted.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;
mod space_support;

use common::{TempDir, record_bytes};
use did::{World, name_key};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::space::SpaceWrite;
use solarpds_store::{Begun, By, RecordWrite, Settled, Store};
use space_support::{ALICE, account, host, make_tables, path, put, record, space, uri};
use std::path::Path;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const NOW: u64 = 1_800_000_000_000_000;

/// Which of the store's files have these bytes in them, as they are on the disk.
fn left_in(db: &Path, bytes: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for end in ["", "-wal", "-journal"] {
        let file = format!("{}{end}", db.display());
        let Ok(there) = std::fs::read(&file) else {
            continue;
        };
        let times = there.windows(bytes.len()).filter(|w| *w == bytes).count();
        if times > 0 {
            found.push(format!("{times} times in s.db{end}"));
        }
    }
    found
}

#[test]
fn the_keys_of_an_account_that_was_given_up_are_off_the_disk() {
    let dir = TempDir::new("off-the-disk-begun");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let one = Begun {
        did: DID.to_owned(),
        handle: "me.example.com".to_owned(),
        hostname: "pds.example.com".to_owned(),
        directory: "https://plc.example.com".to_owned(),
        operation: vec![0xa1, 0x61, b'a', 1],
        signing: SigningKey::from_bytes(Curve::K256, &[0x37; 32]).unwrap(),
        kem: [0x39; 32],
    };
    store.begin_account(&one).unwrap();
    assert!(store.forget_begun_account(DID, false).unwrap());
    drop(store);
    assert!(
        left_in(&db, &[0x37; 32]).is_empty(),
        "{:?}",
        left_in(&db, &[0x37; 32])
    );
}

#[test]
fn a_key_that_was_replaced_is_off_the_disk() {
    let dir = TempDir::new("off-the-disk-replaced");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let old = SigningKey::from_bytes(Curve::K256, &[0x37; 32]).unwrap();
    store.create_account(DID, &old, NOW).unwrap();
    // As with a server running, which keeps the write-ahead log there.
    let _server = Store::open(&db).unwrap();
    let new = SigningKey::from_bytes(Curve::K256, &[0x38; 32]).unwrap();
    store.set_signing_key(DID, &new).unwrap();
    assert!(
        left_in(&db, &[0x37; 32]).is_empty(),
        "{:?}",
        left_in(&db, &[0x37; 32])
    );
}

/// The same for one that the DID names no more, once the directory shows it.
#[test]
fn a_key_whose_place_one_that_waited_has_taken_is_off_the_disk() {
    let mut world = World::new("off-the-disk-waited");
    let db = world.path();
    // As with a server running.
    let server = world.another();
    let account = world.account();
    let old: Vec<u8> = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row("SELECT signing_key FROM account", [], |row| row.get(0))
        .unwrap();
    let old = [
        old[1..].to_vec(),
        server.kem_key(&account).unwrap().unwrap().to_vec(),
    ];
    let next = world.store.next_keys_or_new(&world.did).unwrap();
    let new = world.signed(&world.ours, |state| {
        name_key(state, &next.signing.public());
    });
    world.keep(&new, By::PlcChange).unwrap();
    world.send();
    for key in &old {
        assert!(!left_in(&db, key).is_empty(), "it is in use until then");
    }
    assert!(matches!(world.settle(), Settled::Landed(_)));
    for key in &old {
        assert!(left_in(&db, key).is_empty(), "{:?}", left_in(&db, key));
    }
}

#[test]
fn a_record_deleted_from_a_space_is_off_the_disk() {
    let dir = TempDir::new("off-the-disk-space");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    make_tables(&store, &alice);
    let own = uri(ALICE, "own");
    host(&db, &alice, &own, space_support::PERSONAL);
    let private = record("com.example.note", "for nobody else to read, ever", &[]);
    store
        .space_write(
            &alice,
            space(&own),
            &[put("com.example.note/a", &private)],
            NOW,
        )
        .unwrap();
    let gone = SpaceWrite::Delete {
        path: path("com.example.note/a"),
        or_nothing: false,
    };
    store
        .space_write(&alice, space(&own), &[gone], NOW + 1)
        .unwrap();
    drop(store);
    let left = left_in(&db, b"for nobody else to read, ever");
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_public_record_that_was_deleted_leaves_the_log_in_time() {
    // The log of events keeps the frames for three days, which is what it is for. This
    // is here to tell those from what is left in pages that are free.
    let dir = TempDir::new("off-the-disk-public");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x37; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let record = record_bytes("said in haste and taken back");
    let create = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "a",
        record: &record,
    };
    store.write(DID, &[create], NOW).unwrap();
    let delete = RecordWrite::Delete {
        collection: "app.bsky.feed.post",
        rkey: "a",
    };
    store.write(DID, &[delete], NOW + 1).unwrap();
    // Four days on, two more posts: the first events are trimmed.
    for (n, rkey) in ["b", "c"].into_iter().enumerate() {
        let other = record_bytes("something else");
        let create = RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey,
            record: &other,
        };
        let later = NOW + 4 * 86_400_000_000 + n as u64;
        store.write(DID, &[create], later).unwrap();
    }
    drop(store);
    let left = left_in(&db, b"said in haste and taken back");
    assert!(left.is_empty(), "{left:?}");
}
