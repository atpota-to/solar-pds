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
use solarpds_store::{Begun, Error, PowerState, Store, WriteError};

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
