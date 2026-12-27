//! Review of 4f3ff35. What is said here was so there, and is mended since.
//!
//! A code brought a second time ends its session, but only for ten minutes
//! after it was made: "Codes stay in browsers' histories and in clients'
//! logs, so without an end to this, whoever read one there could sign the
//! person out months later" (`CODE_REPLAY` in `crates/oauth/src/session.rs`).
//!
//! The age of a code is now judged by `Hour::for_code`, which knows the newest
//! post and when the code was made, and not when the session was last
//! refreshed. Where the clock is behind the newest post and that post is
//! older than the session, the code is the newest thing it knows of, and so
//! is no time old. That is every start of a board that wakes in 1970, until
//! it has learned the time, if its owner has not posted since they signed in
//! to the app; and every start for as long as the clock has yet to catch up
//! with a post that was once dated ahead. Whoever finds the code then ends the
//! session with it, weeks later, with no key and no other secret. At 58add5f
//! the session's own last refresh counted, and the code was only refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, now, start};

const SCOPE: &str = "atproto repo:app.bsky.feed.post";
const HOUR: i64 = 3600 * 1_000_000;
const DAY: i64 = 24 * HOUR;

/// What an app is told at its next refresh, after a stranger brought the code
/// it was signed in with five days ago. The server has just been started, with
/// its clock an hour behind the newest post, which was made `posted` hours
/// after the app was signed in to.
fn after_a_stranger(name: &str, posted: i64) -> (u16, String) {
    let mut server = start(name);
    let app = Client::public(1);
    app.publish(&server.world, SCOPE);
    let code = server.approve(&app, SCOPE);
    let tokens = app.exchange(&server, &code).tokens();
    // The clock here is the true one, so all else is dated ahead of it.
    let post = i64::try_from(now()).unwrap() * 1_000_000 + HOUR;
    let signed_in = post - posted * HOUR;
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let dated = db
        .execute(
            "UPDATE oauth_session SET created = ?1, refreshed = ?1 + ?2, expires = ?1 + ?3",
            (signed_in, 5 * DAY, 14 * DAY),
        )
        .unwrap();
    assert_eq!(dated, 1);
    let events = db
        .execute(
            "UPDATE event SET time = ?1 WHERE seq = (SELECT max(seq) FROM event)",
            [post],
        )
        .unwrap();
    assert_eq!(events, 1);
    server.restart();
    // All they have is the code: another key, and not even the verifier.
    let stranger = Client::public(2);
    let told = stranger.exchange(&server, &code).error();
    assert_eq!(told, (400, "invalid_grant".into()));
    app.refresh(&server, &tokens.refresh).error()
}

fn kept() -> (u16, String) {
    (200, String::new())
}

#[test]
fn a_code_from_five_days_ago_signs_nobody_out_where_the_last_post_is_older_still() {
    let answer = after_a_stranger("review23-sessions-code", -1);
    assert_eq!(answer, kept());
}

/// The control: nor does it where there was a post since.
#[test]
fn a_code_from_five_days_ago_signs_nobody_out_where_there_was_a_post_since() {
    let answer = after_a_stranger("review23-sessions-code-post", 5 * 24);
    assert_eq!(answer, kept());
}
