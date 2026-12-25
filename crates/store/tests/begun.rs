//! Accounts that have been begun: kept before anything of them is sent, one for a
//! handle, and gone in the moment that the account is here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Begun, Error, ImportError, ImportOptions, PowerState, Store, WriteError};

const ONE: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
const NOW: u64 = 1_800_000_000_000_000;

/// One for this DID and handle. What the store has of it, it does not judge.
fn begun(did: &str, handle: &str) -> Begun {
    Begun {
        did: did.to_owned(),
        handle: handle.to_owned(),
        hostname: "pds.example.com".to_owned(),
        directory: "https://plc.example.com".to_owned(),
        operation: vec![0xa1, 0x61, b'a', 1],
        signing: SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap(),
        kem: [9; 32],
    }
}

fn dids(store: &Store) -> Vec<String> {
    let all = store.begun_accounts().unwrap();
    all.into_iter().map(|one| one.did).collect()
}

/// Makes the account of one that was begun.
fn keep(store: &Store, one: &Begun) -> Result<(), WriteError> {
    store.keep_published_account(
        &one.did,
        &one.signing,
        Some(&one.kem),
        Some(&one.handle),
        b"\xa0",
        NOW,
    )
}

#[test]
fn what_is_begun_is_there_for_the_next_process() {
    let dir = TempDir::new("begun-kept");
    let store = Store::open(&dir.file("s.db")).unwrap();
    assert!(store.begun_accounts().unwrap().is_empty());
    let one = begun(ONE, "me.example.com");
    assert!(store.begin_account(&one).unwrap().is_none());
    drop(store);
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let kept = store.begun_accounts().unwrap().pop().unwrap();
    assert_eq!(kept.did, one.did);
    assert_eq!(kept.handle, one.handle);
    assert_eq!(kept.hostname, one.hostname);
    assert_eq!(kept.directory, one.directory);
    assert_eq!(kept.operation, one.operation);
    assert_eq!(kept.signing.to_bytes(), one.signing.to_bytes());
    assert_eq!(kept.signing.curve(), Curve::K256);
    assert_eq!(kept.kem, one.kem);
    // It is no account, and the store's own secrets are as they were.
    assert!(store.account_dids().unwrap().is_empty());
    let secret = store.secret("session").unwrap();
    assert_eq!(store.secret("session").unwrap(), secret);
    assert_eq!(dids(&store), [ONE]);
}

/// The keys are not to end up where somebody prints one.
#[test]
fn its_keys_are_not_shown() {
    let shown = format!("{:?}", begun(ONE, "me.example.com"));
    assert!(shown.contains(ONE), "{shown}");
    assert!(
        !shown.contains("signing") && !shown.contains("kem"),
        "{shown}"
    );
    assert!(!shown.contains("9, 9"), "{shown}");
}

/// Whoever comes second for a handle is given the first.
#[test]
fn there_is_one_for_a_handle() {
    let dir = TempDir::new("begun-one");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let second = Store::open(&dir.file("s.db")).unwrap();
    let one = begun(ONE, "me.example.com");
    assert!(store.begin_account(&one).unwrap().is_none());
    let given = second.begin_account(&begun(OTHER, "me.example.com"));
    assert_eq!(given.unwrap().unwrap().did, ONE);
    assert_eq!(dids(&store), [ONE]);
    // For another handle there can be another.
    assert!(
        second
            .begin_account(&begun(OTHER, "you.example.com"))
            .unwrap()
            .is_none()
    );
    assert_eq!(dids(&store), [ONE, OTHER]);
}

#[test]
fn none_is_begun_for_a_handle_that_an_account_here_has() {
    let dir = TempDir::new("begun-taken");
    let store = Store::open(&dir.file("s.db")).unwrap();
    keep(&store, &begun(ONE, "me.example.com")).unwrap();
    let refused = store.begin_account(&begun(OTHER, "me.example.com"));
    assert!(matches!(refused, Err(Error::HandleTaken(_))), "{refused:?}");
    assert!(dids(&store).is_empty());
}

#[test]
fn nothing_of_it_changes_while_writes_are_closed() {
    let dir = TempDir::new("begun-closed");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let (one, other) = (begun(ONE, "me.example.com"), begun(OTHER, "b.example.com"));
    store.begin_account(&one).unwrap();
    store.set_power(PowerState::WindingDown, None, NOW).unwrap();
    let closed = |e: Error| assert!(matches!(e, Error::WritesClosed), "{e:?}");
    closed(store.begin_account(&other).unwrap_err());
    closed(store.send_begun_again(ONE).unwrap_err());
    closed(store.forget_begun_account(ONE, true).unwrap_err());
    closed(store.forget_begun_account(ONE, false).unwrap_err());
    assert_eq!(dids(&store), [ONE]);
    // But for the account itself, once it is public.
    keep(&store, &one).unwrap();
    assert!(store.account(ONE).unwrap().is_some());
    assert!(dids(&store).is_empty());
}

#[cfg(unix)]
#[test]
fn none_is_kept_where_others_can_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("begun-private");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let open = std::fs::Permissions::from_mode(0o644);
    std::fs::set_permissions(dir.file("s.db"), open).unwrap();
    let refused = store.begin_account(&begun(ONE, "me.example.com"));
    assert!(matches!(refused, Err(Error::NotPrivate(_))), "{refused:?}");
    assert!(dids(&store).is_empty());
}

/// The run that began it forgets it only as long as it is the only one that can have
/// sent it: what another run sent may have been taken.
#[test]
fn it_is_not_forgotten_once_another_run_may_have_sent_it() {
    let dir = TempDir::new("begun-forget");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let one = begun(ONE, "me.example.com");
    store.begin_account(&one).unwrap();
    assert!(store.forget_begun_account(ONE, true).unwrap());
    assert!(dids(&store).is_empty());
    assert!(!store.send_begun_again(ONE).unwrap());
    assert!(!store.forget_begun_account(ONE, true).unwrap());

    store.begin_account(&one).unwrap();
    assert!(store.send_begun_again(ONE).unwrap());
    assert!(!store.forget_begun_account(ONE, true).unwrap());
    assert_eq!(dids(&store), [ONE]);
    // Whoever gives it up by name does.
    assert!(!store.forget_begun_account(OTHER, false).unwrap());
    assert!(store.forget_begun_account(ONE, false).unwrap());
    assert!(dids(&store).is_empty());
}

/// The account, its handle and its document come together, and what was begun goes
/// with that. If they cannot, it is all as it was.
#[test]
fn the_account_comes_whole_or_not_at_all() {
    let dir = TempDir::new("begun-whole");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let (one, other) = (begun(ONE, "me.example.com"), begun(OTHER, "b.example.com"));
    store.begin_account(&one).unwrap();
    store.begin_account(&other).unwrap();
    keep(&store, &one).unwrap();
    let account = store.account(ONE).unwrap().unwrap();
    assert_eq!(account.handle.as_deref(), Some("me.example.com"));
    assert_eq!(store.did_doc(&account).unwrap(), Some(b"\xa0".to_vec()));
    assert_eq!(dids(&store), [OTHER]);

    // Somebody here was given that handle since.
    store
        .set_identity(ONE, Some("b.example.com"), b"\xa0", NOW)
        .unwrap();
    let events = store.events_after(0, 100).unwrap().len();
    let refused = keep(&store, &other);
    assert!(
        matches!(&refused, Err(WriteError::Store(Error::HandleTaken(_)))),
        "{refused:?}"
    );
    assert_eq!(store.account(OTHER).unwrap(), None);
    assert_eq!(store.events_after(0, 100).unwrap().len(), events);
    assert_eq!(dids(&store), [OTHER]);
}

/// Whatever else makes an account of the DID would give it other keys than its operation
/// names, or none.
#[test]
fn nothing_else_makes_an_account_of_a_did_that_is_begun() {
    let dir = TempDir::new("begun-only");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let (key, kem) = (
        SigningKey::from_bytes(Curve::K256, &[8; 32]).unwrap(),
        [5; 32],
    );
    let there = Store::open(&dir.file("there.db")).unwrap();
    there.create_account(ONE, &key, NOW).unwrap();
    let mut car = Vec::new();
    there.export_repo(ONE, &mut car).unwrap();

    let one = begun(ONE, "me.example.com");
    store.begin_account(&one).unwrap();
    let options = ImportOptions::default();
    for refused in [
        store.create_account(ONE, &key, NOW).map(|_| ()),
        store
            .create_account_with_kem(ONE, &key, &kem, NOW)
            .map(|_| ()),
    ] {
        assert!(
            matches!(&refused, Err(WriteError::Store(Error::Begun(did))) if did == ONE),
            "{refused:?}"
        );
    }
    for refused in [
        store.import_repo(&mut car.as_slice(), &options),
        store.replace_repo(&mut car.as_slice(), &options),
    ] {
        assert!(
            matches!(&refused, Err(ImportError::Store(Error::Begun(did))) if did == ONE),
            "{refused:?}"
        );
    }
    assert_eq!(store.account(ONE).unwrap(), None);
    // Another DID is not in its way, and neither is this one once it is given up.
    store.create_account(OTHER, &key, NOW).unwrap();
    assert!(store.forget_begun_account(ONE, false).unwrap());
    store.import_repo(&mut car.as_slice(), &options).unwrap();
}

/// A run that still has it puts it back, and nobody forgets it by himself after that.
#[test]
fn one_that_is_forgotten_can_be_put_back() {
    let dir = TempDir::new("begun-again");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let one = begun(ONE, "me.example.com");
    store.begin_account(&one).unwrap();
    assert!(!store.begin_account_again(&one).unwrap());
    assert!(store.forget_begun_account(ONE, false).unwrap());
    assert!(store.begin_account_again(&one).unwrap());
    assert_eq!(dids(&store), [ONE]);
    assert!(!store.forget_begun_account(ONE, true).unwrap());
    // Beside another for the same handle, too.
    assert!(store.forget_begun_account(ONE, false).unwrap());
    store
        .begin_account(&begun(OTHER, "me.example.com"))
        .unwrap();
    store.set_power(PowerState::Asleep, None, NOW).unwrap();
    let closed = store.begin_account_again(&one);
    assert!(matches!(closed, Err(Error::WritesClosed)), "{closed:?}");
    store.set_power(PowerState::Awake, None, NOW).unwrap();
    assert!(store.begin_account_again(&one).unwrap());
    assert_eq!(dids(&store), [ONE, OTHER]);
    // Not once its account is here.
    keep(&store, &one).unwrap();
    assert!(!store.begin_account_again(&one).unwrap());
    assert_eq!(dids(&store), [OTHER]);
}

/// A row that does not read, or that is named after another DID, is told apart, stops no
/// other, and can be taken away by its name.
#[test]
fn one_that_does_not_read_is_in_nobodys_way() {
    let dir = TempDir::new("begun-broken");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.begin_account(&begun(ONE, "me.example.com")).unwrap();
    store
        .begin_account(&begun(OTHER, "you.example.com"))
        .unwrap();
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    let third = "did:plc:cccccccccccccccccccccccc";
    for sql in [
        format!("UPDATE secret SET value = x'78' WHERE name = 'begun-account:{ONE}'"),
        format!(
            "UPDATE secret SET name = 'begun-account:{third}' WHERE name = 'begun-account:{OTHER}'"
        ),
    ] {
        assert_eq!(conn.execute(&sql, []).unwrap(), 1);
    }
    assert!(dids(&store).is_empty());
    assert_eq!(store.broken_begun_accounts().unwrap(), [ONE, third]);
    // Whose handle it was is not known any more.
    let fourth = begun("did:plc:dddddddddddddddddddddddd", "me.example.com");
    assert!(store.begin_account(&fourth).unwrap().is_none());
    assert_eq!(dids(&store), std::slice::from_ref(&fourth.did));
    assert!(!store.forget_begun_account(OTHER, false).unwrap());
    for did in [ONE, third] {
        assert!(store.forget_begun_account(did, false).unwrap());
    }
    assert!(store.broken_begun_accounts().unwrap().is_empty());
}

/// The account's key is not put where others can read it either, and what was begun stays.
#[cfg(unix)]
#[test]
fn no_account_is_made_of_it_where_others_can_read_its_key() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("begun-private-account");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let one = begun(ONE, "me.example.com");
    store.begin_account(&one).unwrap();
    let mode = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(dir.file("s.db"), mode).unwrap();
    };
    mode(0o644);
    let refused = keep(&store, &one);
    assert!(
        matches!(&refused, Err(WriteError::Store(Error::NotPrivate(_)))),
        "{refused:?}"
    );
    assert_eq!(store.account(ONE).unwrap(), None);
    assert_eq!(dids(&store), [ONE]);
    mode(0o600);
    keep(&store, &one).unwrap();
}
