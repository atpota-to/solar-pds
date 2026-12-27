//! Review of cc2dc87. A rule that holds and that no test held in the server.
//!
//! Whether an app's document is due to be read again is asked by the
//! session's own time, and by the clock as well where that is not behind,
//! since in a session dated ahead the first stands still (`look_is_due`).
//! The rules' own tests hold it. That the server tells them whether the clock
//! is behind, no test did: told that it is, they would leave the document
//! unread until the clock had caught up, and a key that its owner took away
//! would be good for weeks.
//!
//! This passes at 1383651, and fails if the hour that `exchanged` in
//! `desk.rs` asks with says that the clock is behind. The control is an app
//! whose document still has its key.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod oauth_support;

use oauth_support::{Client, start};

const SCOPE: &str = "atproto repo:app.bsky.feed.post";
const DAY: i64 = 24 * 3600 * 1_000_000;

/// What an app is told at its first refresh. It was signed in to while the
/// clock was twenty days ahead, the clock has been put right since, and its
/// document has the key of `now_has` in it.
fn told(name: &str, now_has: &Client) -> (u16, String) {
    let server = start(name);
    let app = Client::keyed(1);
    let tokens = app.sign_in(&server, SCOPE);
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let ahead = "UPDATE oauth_session SET created = created + ?1, refreshed = refreshed + ?1,
             expires = expires + ?1, key_checked = key_checked + ?1";
    assert_eq!(db.execute(ahead, [20 * DAY]).unwrap(), 1);
    now_has.publish(&server.world, SCOPE);
    app.refresh(&server, &tokens.refresh).error()
}

#[test]
fn a_key_taken_out_of_the_document_is_missed_at_once_in_a_session_dated_ahead() {
    let answer = told("review24-rest-key-gone", &Client::keyed(7));
    assert_eq!(answer, (400, "invalid_grant".into()));
}

#[test]
fn control_one_that_is_still_in_it_goes_on() {
    let answer = told("review24-rest-key-there", &Client::keyed(1));
    assert_eq!(answer, (200, String::new()));
}
