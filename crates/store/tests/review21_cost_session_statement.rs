//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! Looking up an app's session has its SQL worked out again every time.
//!
//! The statement is kept between calls, but SQLite marks it as one whose
//! plan may depend on the value it is given, and so compiles it afresh each
//! time a new one is bound. That is nine tenths of what the lookup costs,
//! about 250,000 instructions, and a request from an app signed in with
//! OAuth pays it once to read and three times to write. The other things
//! asked of the store for those two are compiled once.
//!
//! What is timed is one lookup against another in the same store, the least
//! of many rounds of each, so that how fast the machine is and what else it
//! is doing are the same for both.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Approved, NewSession, SessionId, Store};
use std::hint::black_box;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:oooooooooooooooooooooooo";
const NOW: u64 = 1_800_000_000_000_000;

/// How many times over one lookup may cost what the other does. Compiled
/// once, a session's is about twice an account's. Compiled every time, it is
/// more than ten times.
const MOST: u32 = 5;

/// A store with one account and one session of an app.
fn store(dir: &TempDir) -> (Store, SessionId) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store.set_account_password(&account, false, NOW).unwrap();
    let hash = store.check_account_password(&account, &password).unwrap();
    let asks = NewSession {
        client_id: "https://app.example/client-metadata.json",
        client_key: None,
        dpop_jkt: Some("thumbprint"),
        asked: "atproto transition:generic",
        scope: "atproto transition:generic",
        redirect_uri: "https://app.example/back",
        challenge: "challenge",
        refreshes: true,
        expires: NOW + 1_000_000_000_000,
    };
    match store.approve(&account, &hash.unwrap(), &asks, NOW).unwrap() {
        Approved::Made(id) => (store, id),
        other => panic!("{other:?}"),
    }
}

/// The least time fifty of each take, in many rounds turn about.
fn least(mut one: impl FnMut(), mut other: impl FnMut()) -> (Duration, Duration) {
    let time = |ask: &mut dyn FnMut()| {
        let began = Instant::now();
        for _ in 0..50 {
            ask();
        }
        began.elapsed()
    };
    let mut best = (Duration::MAX, Duration::MAX);
    for _ in 0..60 {
        best.0 = best.0.min(time(&mut one));
        best.1 = best.1.min(time(&mut other));
    }
    best
}

#[test]
fn finding_a_session_costs_no_more_than_a_few_times_what_finding_an_account_does() {
    let dir = TempDir::new("review21-session-statement");
    let (store, id) = store(&dir);
    let (session, account) = least(
        || assert!(black_box(store.oauth_session(&id).unwrap()).is_some()),
        || assert!(black_box(store.account(DID).unwrap()).is_some()),
    );
    assert!(
        session < account * MOST,
        "fifty sessions took {session:?} and fifty accounts {account:?}"
    );
}

/// The control: another lookup of OAuth's own in the same store, whose
/// statement is compiled once.
#[test]
fn finding_a_used_challenge_costs_no_more_than_a_few_times_what_finding_an_account_does() {
    let dir = TempDir::new("review21-challenge-statement");
    let (store, _) = store(&dir);
    let owner = store.account(DID).unwrap().unwrap();
    let (challenge, account) = least(
        || {
            assert!(black_box(
                store.oauth_challenge_used(&owner, "challenge").unwrap()
            ))
        },
        || assert!(black_box(store.account(DID).unwrap()).is_some()),
    );
    assert!(
        challenge < account * MOST,
        "fifty challenges took {challenge:?} and fifty accounts {account:?}"
    );
}
