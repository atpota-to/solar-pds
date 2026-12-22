//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! A box whose clock was once a year ahead, and that made one commit then.
//! The clock is put right, and `solarpds wake --trust-clock` opens writes, as
//! docs/power.md says. From then on the newest thing written down is a year
//! ahead, so that is the time OAuth's ages are judged by, and it is what the
//! time goes back to at every start: how long the server was up before is
//! written nowhere. On a box that is started each morning nothing grows older
//! than a day until the year has passed. A session of two weeks does not end,
//! the document of an app with a key is not looked at again on a box up for
//! under six hours at a time, and an access token whose twenty-five minutes
//! were over last night is good again this morning.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Approved, Change, NewSession, RecordWrite, Store};

const DID: &str = "did:plc:oooooooooooooooooooooooo";
const NOW: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 3600 * 1_000_000;
const DAY: u64 = 24 * HOUR;

/// Signs in to an app on a box that made its last commit with the clock this
/// far ahead, and starts the box afresh each morning. The app refreshes every
/// hour. Returns the day on which the session is found to be over, which is
/// looked for a month long.
fn day_it_ends(name: &str, ahead: u64) -> Option<u64> {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW - DAY).unwrap();
    let post = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "one",
        record: &common::record_bytes("hello"),
    };
    store.write(DID, &[post], NOW + ahead).unwrap();

    let account = store.account(DID).unwrap().unwrap();
    let password = store.set_account_password(&account, false, NOW).unwrap();
    let hash = store
        .check_account_password(&account, &password)
        .unwrap()
        .unwrap();
    let approved = store.oauth_now(NOW).unwrap();
    let new = NewSession {
        client_id: "https://app.example/client-metadata.json",
        client_key: None,
        dpop_jkt: Some("thumbprint"),
        asked: "atproto",
        scope: "atproto",
        redirect_uri: "https://app.example/back",
        challenge: "challenge",
        refreshes: true,
        expires: approved + 14 * DAY,
    };
    let Approved::Made(id) = store.approve(&account, &hash, &new, approved).unwrap() else {
        panic!("not approved");
    };
    drop(store);

    (0..31).find(|day| {
        let store = Store::open(&path).unwrap();
        // The server's own reckoning (`Memory::time`): the newest time
        // written down as of the start and what it has been up for, or the
        // clock's if that is later.
        let started = store.oauth_now(NOW + day * DAY).unwrap();
        (0..24).any(|hour| {
            let clock = NOW + day * DAY + hour * HOUR;
            let time = (started + hour * HOUR).max(clock);
            let there = store
                .turn(&id, |there| Change::Move {
                    generation: there.generation + 1,
                    brought: 0,
                    jkt: "thumbprint".into(),
                    refreshed: time,
                    expires: there.expires,
                    key_checked: None,
                })
                .unwrap()
                .unwrap();
            there.expires <= time
        })
    })
}

#[test]
fn a_session_of_two_weeks_ends_after_two_weeks() {
    assert_eq!(day_it_ends("thief-clock-right", 0), Some(14));
}

#[test]
fn a_session_of_two_weeks_ends_on_a_box_whose_clock_was_once_ahead() {
    let day = day_it_ends("thief-clock-ahead", 365 * DAY);
    assert!(day.is_some(), "still good after a month");
}
