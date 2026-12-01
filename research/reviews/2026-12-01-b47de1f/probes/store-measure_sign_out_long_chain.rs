//! b47de1f makes signing out end every token of the session, before the one
//! given and after it, with a recursive query in `revoke_refresh_token`
//! (crates/store/src/session.rs). The walk back joins on `next_id`, which
//! has no index: each step of the walk reads the whole `refresh_token`
//! table. A session's chain holds every token used in the last two hours,
//! and nothing bounds how many refreshes a client may make in two hours, so
//! one `deleteSession` costs the chain's length times the table's size,
//! all of it in one statement with the store taken: every other request
//! waits for it.
//!
//! The walk forward goes by `id`, the primary key, and costs nothing like
//! it, which is the control: the same chain, signed out with its first
//! token instead of its last.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:ssssssssssssssssssssssss";
const NOW: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 3600 * 1_000_000;
const DAY: u64 = 24 * HOUR;
/// What the server gives a used token: two hours.
const GRACE: u64 = 2 * HOUR;

/// Chain length. 20,000 refreshes in two hours is under three a second,
/// each a small request with the session's own refresh token.
const CHAIN: usize = 20_000;

/// A store with one account, one app password, and one session refreshed
/// `CHAIN` times within its two hours of grace, as a client that refreshes
/// in a loop leaves it: the ids of the session's tokens, oldest first.
fn chained(dir: &TempDir) -> (Store, Vec<String>) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    let ids: Vec<String> = (0..=CHAIN).map(|i| format!("{i:064x}")).collect();
    store
        .keep_refresh_token(&ids[0], &account, "phone", NOW + 90 * DAY, NOW)
        .unwrap();
    let began = Instant::now();
    for i in 0..CHAIN {
        // A third of a second apart: 20,000 in under two hours.
        let now = NOW + (i as u64 + 1) * 300_000;
        let used = store
            .use_refresh_token(&ids[i], &ids[i + 1], now, GRACE, now + 90 * DAY)
            .unwrap()
            .unwrap();
        assert_eq!(used.next_id, ids[i + 1]);
    }
    eprintln!(
        "{CHAIN} refreshes took {:?} in all",
        began.elapsed()
    );
    (store, ids)
}

fn timed(store: &Store, id: &str) -> Duration {
    let began = Instant::now();
    assert!(store.revoke_refresh_token(id).unwrap());
    began.elapsed()
}

#[test]
fn signing_out_at_the_end_of_a_long_chain_holds_the_store() {
    let dir = TempDir::new("review10-long-chain-back");
    let (store, ids) = chained(&dir);
    let took = timed(&store, &ids[CHAIN]);
    eprintln!("signing out with the newest token of {CHAIN}: {took:?}");
    // Every token of the session is gone.
    assert_eq!(
        store
            .use_refresh_token(&ids[CHAIN - 1], "x", NOW + (CHAIN as u64 + 1) * 300_000, GRACE, NOW + 90 * DAY)
            .unwrap(),
        None
    );
    assert!(
        took < Duration::from_secs(1),
        "one sign-out held the store for {took:?}, walking back {CHAIN} tokens one \
         table scan at a time"
    );
}

#[test]
fn signing_out_at_the_start_of_the_same_chain_is_quick() {
    // The control: forward, by the primary key.
    let dir = TempDir::new("review10-long-chain-ahead");
    let (store, ids) = chained(&dir);
    let took = timed(&store, &ids[0]);
    eprintln!("signing out with the oldest token of {CHAIN}: {took:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");
}
