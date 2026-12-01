//! d404ee1 has the store keep a used refresh token "while any later token
//! of its session is still good" (`CLEAR_SPENT_TOKENS` in
//! crates/store/src/session.rs). Each refresh gives the new token ninety
//! days, so a session in daily use never runs out, and nothing of it is
//! ever cleared: the store keeps one row for every refresh the session has
//! ever made. Every refresh and every sign-in of the account then walks all
//! of those rows again (the recursive `keep` query, on `next_id`, which has
//! no index), inside a transaction that holds the store, so the time each
//! takes grows with the age of the account's sessions.
//!
//! b47de1f cleared a used token two hours after its use, so a session held
//! one or two rows however long it lived. The reference does the same.
//!
//! Here one app session refreshes every two hours, as the Bluesky app does
//! when its access token runs out, for 83 days. The finding test counts
//! the rows left; the control checks the store still answers.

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
/// Refreshes, two hours apart: 83 days of one app in use.
const REFRESHES: usize = 1000;

/// A store with one session refreshed `REFRESHES` times, two hours apart;
/// returns it, how long the last refresh took, how many rows the store
/// keeps for refresh tokens, and the session's latest token. Each refresh
/// uses the id the store names for the replacement, as the server does.
fn aged(dir: &TempDir) -> (Store, Duration, i64, String) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    store
        .keep_refresh_token("t0", &account, "phone", NOW + 90 * DAY, NOW)
        .unwrap();
    let mut last = Duration::ZERO;
    let mut current = "t0".to_owned();
    for i in 0..REFRESHES {
        let now = NOW + (i as u64 + 1) * 2 * HOUR;
        let began = Instant::now();
        let used = store
            .use_refresh_token(&current, &format!("t{}", i + 1), now, GRACE, now + 90 * DAY)
            .unwrap();
        last = began.elapsed();
        current = used.expect("refresh").next_id;
    }
    let rows: i64 = rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .query_row("SELECT count(*) FROM refresh_token", [], |r| r.get(0))
        .unwrap();
    (store, last, rows, current)
}

#[test]
fn a_session_in_daily_use_keeps_a_row_for_every_refresh() {
    let dir = TempDir::new("review11-refresh-rows-grow");
    let (_store, last, rows, _) = aged(&dir);
    eprintln!("{REFRESHES} refreshes leave {rows} rows; the last refresh took {last:?}");
    assert!(
        rows <= 10,
        "one session refreshed {REFRESHES} times over 83 days leaves {rows} refresh-token \
         rows, one for every refresh it ever made, and every refresh and sign-in walks \
         them all again (the last took {last:?})"
    );
}

#[test]
fn the_aged_session_still_refreshes_and_signs_out() {
    // The control: whatever is kept, the session still works and ends.
    let dir = TempDir::new("review11-refresh-rows-control");
    let (store, _, _, latest) = aged(&dir);
    let now = NOW + (REFRESHES as u64 + 1) * 2 * HOUR;
    assert!(store.revoke_refresh_token(&latest).unwrap());
    assert!(
        store
            .use_refresh_token(&latest, "after", now, GRACE, now + 90 * DAY)
            .unwrap()
            .is_none()
    );
}
