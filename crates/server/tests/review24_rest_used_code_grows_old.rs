//! Review of cc2dc87. A rule that holds and that no test held in the server.
//!
//! A code brought a second time ends its session, for ten minutes. Where the
//! clock is behind, a used code is as old as its session has got since, and
//! what has gone by since that was last given tokens counts. The rules say so
//! (`Hour::for_code`), and their own tests hold it. That the server tells
//! them how long ago that was (`exchanged` in `desk.rs`) no test said. Told
//! that it was this moment, a used code would stay as young as it was at the
//! session's last refresh for as long as the server is up, and whoever finds
//! it could end the session with it.
//!
//! This passes at 1383651, and fails if `hour.for_code` is given a recall of
//! nothing there. The control is a code that is still young.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod oauth_support;

use oauth_support::{Client, now, start};
use std::time::Duration;

const SCOPE: &str = "atproto repo:app.bsky.feed.post";
const SECOND: i64 = 1_000_000;
const HOUR: i64 = 3600 * SECOND;

/// What an app is told at its next refresh, after a stranger brought the code
/// it was signed in with. The clock is an hour behind the session, whose last
/// refresh was so many seconds after it was made, and the server was started
/// three seconds ago.
fn after_a_stranger(name: &str, refreshed: i64) -> (u16, String) {
    let mut server = start(name);
    let app = Client::public(1);
    app.publish(&server.world, SCOPE);
    let code = server.approve(&app, SCOPE);
    let tokens = app.exchange(&server, &code).tokens();
    let made = i64::try_from(now()).unwrap() * SECOND + HOUR;
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let dated = db
        .execute(
            "UPDATE oauth_session SET created = ?1, refreshed = ?1 + ?2, expires = ?1 + ?3",
            (made, refreshed * SECOND, 24 * HOUR),
        )
        .unwrap();
    assert_eq!(dated, 1);
    // The newest thing written down is older than the session.
    let events = db
        .execute(
            "UPDATE event SET time = ?1 WHERE seq = (SELECT max(seq) FROM event)",
            [made - HOUR / 2],
        )
        .unwrap();
    assert_eq!(events, 1);
    server.restart();
    std::thread::sleep(Duration::from_secs(3));
    let stranger = Client::public(2);
    let told = stranger.exchange(&server, &code).error();
    assert_eq!(told, (400, "invalid_grant".into()));
    app.refresh(&server, &tokens.refresh).error()
}

#[test]
fn a_used_code_grows_old_while_the_server_is_up_with_its_clock_behind() {
    let answer = after_a_stranger("review24-rest-used-code", 10 * 60 - 1);
    assert_eq!(answer, (200, String::new()));
}

#[test]
fn control_one_that_is_not_ten_minutes_old_ends_its_session() {
    let answer = after_a_stranger("review24-rest-used-code-young", 5 * 60);
    assert_eq!(answer, (400, "invalid_grant".into()));
}
