//! What whoever has the box is shown of it: the accounts, how many apps each has let in,
//! and how much room all of it takes.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{Repo, TempDir};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{
    Account, AccountHere, Approved, Change, ClientKey, ImportOptions, KEYED_IDLE, NewSession,
    SPARE_BYTES, Store,
};

/// 26 December 2026, in microseconds.
const NOW: u64 = 1_798_243_200_000_000;
const DAY: u64 = 86_400_000_000;

fn add(store: &Store, did: &str) -> Account {
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(did, &key, NOW).unwrap();
    store.account(did).unwrap().unwrap()
}

/// Lets an app in at `at`, one with a key of its own if `keyed`, and has it bring its
/// code if `brought`.
fn app(store: &Store, account: &Account, name: &str, at: u64, keyed: bool, brought: bool) {
    let password = store.set_account_password(account, true, NOW).unwrap();
    let hash = store.check_account_password(account, &password).unwrap();
    let key = ClientKey {
        id: "1".into(),
        x: "x".repeat(43),
        y: "y".repeat(43),
    };
    let new = NewSession {
        client_id: "https://app.example/client.json",
        client_key: keyed.then_some(&key),
        dpop_jkt: None,
        asked: "atproto",
        scope: "atproto",
        redirect_uri: "https://app.example/back",
        challenge: name,
        refreshes: true,
        expires: NOW + 400 * DAY,
    };
    let made = store.approve(account, &hash.unwrap(), &new, at).unwrap();
    let Approved::Made(id) = made else {
        panic!("{made:?}");
    };
    if brought {
        let on = |code: &solarpds_store::OauthSession| Change::Move {
            generation: 1,
            brought: 0,
            jkt: "thumbprint".into(),
            refreshed: at,
            expires: code.expires,
            key_checked: code.key_checked,
        };
        store.turn(&id, on).unwrap().unwrap();
    }
}

#[test]
fn each_account_is_there_with_what_is_its_own() {
    let dir = TempDir::new("here-accounts");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    // One that has records and pictures, which came with it.
    let blobs = vec![
        (b"\x89PNG one".to_vec(), "image/png"),
        (vec![0xff; 200_000], "image/jpeg"),
    ];
    let repo = Repo::build_with_blobs("did:web:ada.test", 5, 4, &blobs);
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let ada = store.account("did:web:ada.test").unwrap().unwrap();
    for (bytes, _) in &blobs {
        store.add_blob(&ada, &mut &bytes[..]).unwrap();
    }
    store
        .set_identity("did:web:ada.test", Some("ada.test"), &[0xa0], NOW)
        .unwrap();
    // One that is new, and one that is switched off.
    let bo = add(&store, "did:web:bo.test");
    add(&store, "did:web:0.test");
    store.deactivate("did:web:0.test", NOW).unwrap();

    // Signed in: two apps, and not one that has not brought its code. One of them has a
    // key, and is over when it was not seen for long enough.
    app(&store, &ada, "one", NOW, false, true);
    app(&store, &ada, "two", NOW - KEYED_IDLE, true, true);
    app(&store, &ada, "code", NOW, false, false);
    // And whatever has these two app passwords, however often. The third is over.
    for (id, name, expires) in [
        ("a", "phone", NOW + DAY),
        ("b", "phone", NOW + DAY),
        ("c", "laptop", NOW + DAY),
        ("d", "old", NOW),
    ] {
        store
            .keep_refresh_token(id, &ada, name, expires, NOW - DAY)
            .unwrap();
    }
    store
        .keep_refresh_token("e", &bo, "phone", NOW + DAY, NOW)
        .unwrap();

    let here = store.here(NOW - 1, 100).unwrap();
    let apps: Vec<u64> = here.accounts.iter().map(|account| account.apps).collect();
    assert_eq!(apps, [5, 1, 0]);
    let mut here = store.here(NOW, 100).unwrap();
    assert!(!here.more);
    let last = |did: &str| AccountHere {
        did: did.into(),
        handle: None,
        active: true,
        wrote: None,
        apps: 0,
        file_bytes: 0,
    };
    assert_eq!(
        here.accounts,
        [
            AccountHere {
                handle: Some("ada.test".into()),
                wrote: Some(ada.rev.timestamp_micros()),
                apps: 3,
                file_bytes: 200_008,
                ..last("did:web:ada.test")
            },
            AccountHere {
                apps: 1,
                ..last("did:web:bo.test")
            },
            AccountHere {
                active: false,
                ..last("did:web:0.test")
            }
        ]
    );
    assert_eq!(here.file_bytes, 200_008);

    // No more than were asked for, in the order in which they came.
    let first = here.accounts.remove(0);
    let one = store.here(NOW, 1).unwrap();
    assert!(one.more && one.accounts == [first] && one.file_bytes == 200_008);
    assert!(!store.here(NOW, 3).unwrap().more);
}

#[test]
fn the_store_says_how_large_it_is_and_whether_there_is_room_to_end_something() {
    let dir = TempDir::new("here-room");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let here = store.here(NOW, 100).unwrap();
    assert!(here.accounts.is_empty() && !here.more && here.file_bytes == 0);
    add(&store, "did:web:ada.test");
    let here = store.here(NOW, 100).unwrap();
    let bytes = |name: &str| std::fs::metadata(dir.file(name)).map_or(0, |meta| meta.len());
    // What is new in it is still in the log beside it.
    assert!(bytes("s.db-wal") > 0);
    assert_eq!(here.store_bytes, bytes("s.db") + bytes("s.db-wal"));

    // The room is made by a server when it starts, and a command may have used it.
    assert!(!here.has_spare);
    assert!(store.keep_spare().unwrap());
    assert!(store.here(NOW, 100).unwrap().has_spare);
    let spare = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.file("s.db.spare"));
    spare.unwrap().set_len(SPARE_BYTES - 1).unwrap();
    assert!(!store.here(NOW, 100).unwrap().has_spare);
}
