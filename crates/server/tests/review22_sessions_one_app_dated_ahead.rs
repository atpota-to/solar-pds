//! Review of 58add5f. What is said here was so there, and is mended since.
//!
//! It is about the change to the time OAuth's ages are judged by.
//!
//! `Store::oauth_newest` counts the times of the sessions' own refreshes
//! whenever the clock is behind the newest commit or event. Its comment says
//! that they are left out otherwise "so that an app which refreshed while the
//! clock was ahead, with nothing else written, takes no other with it". It
//! takes every other with it at the next start with the clock behind, which
//! on a board that wakes in 1970 is every start.
//!
//! The clock was once two months ahead, and one app was signed in to then.
//! Nothing was posted. The clock was put right, and all went well. At a later
//! start the clock is an hour behind the last post for as long as it takes to
//! learn the time. The server takes the newest refresh in the store for the
//! time, which is that one app's, and goes on from there until it is started
//! again, whatever the clock says later. By that time the other apps have
//! been signed in for more than their fourteen days, or unused for more than
//! ninety, and each is told `invalid_grant` when it next refreshes, at which
//! it forgets the session for good.
//!
//! At 2af7278 the time was the last post's, and nobody was signed out. The
//! first two tests failed at 58add5f. The other two show that it took both: the
//! one app dated ahead, and the clock behind at the start. The last shows that
//! it took no start: a clock set back by a few seconds after a post did it too.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, Server, start};

const SCOPE: &str = "atproto repo:app.bsky.feed.post";
const HOUR: i64 = 3600 * 1_000_000;
const DAY: i64 = 24 * HOUR;

/// What an app that signed in today is told when it refreshes, on a server
/// that is started again. `ahead` is how far ahead the clock was when someone
/// signed in to another app, and `behind` how far behind the newest event it
/// is at the start.
fn refreshed(name: &str, app: &Client, ahead: i64, behind: i64) -> (u16, String) {
    let mut server: Server = start(name);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    let other = Client {
        id: "https://other.example.com/client.json".into(),
        ..Client::public(9)
    };
    other.sign_in(&server, SCOPE);
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let moved = db
        .execute(
            "UPDATE oauth_session SET created = created + ?1, refreshed = refreshed + ?1,
                 expires = expires + ?1 WHERE client_id = ?2",
            (ahead, &other.id),
        )
        .unwrap();
    assert_eq!(moved, 1);
    let now = i64::try_from(oauth_support::now()).unwrap() * 1_000_000;
    let events = db
        .execute(
            "UPDATE event SET time = ?1 WHERE seq = (SELECT max(seq) FROM event)",
            [now + behind],
        )
        .unwrap();
    assert_eq!(events, 1);
    server.restart();
    app.refresh(&server, &tokens.refresh).error()
}

fn kept() -> (u16, String) {
    (200, String::new())
}

#[test]
fn an_app_dated_two_months_ahead_signs_no_other_out_when_the_clock_starts_behind() {
    let app = Client::public(1);
    let answer = refreshed("review22-sessions-ahead", &app, 60 * DAY, HOUR);
    assert_eq!(answer, kept());
}

#[test]
fn nor_does_one_dated_a_year_ahead_sign_out_an_app_with_a_key() {
    let app = Client::keyed(1);
    let answer = refreshed("review22-sessions-ahead-key", &app, 365 * DAY, HOUR);
    assert_eq!(answer, kept());
}

#[test]
fn a_clock_that_starts_behind_signs_nobody_out_by_itself() {
    let app = Client::public(1);
    let answer = refreshed("review22-sessions-behind", &app, 0, HOUR);
    assert_eq!(answer, kept());
}

#[test]
fn an_app_dated_ahead_signs_nobody_out_while_the_clock_is_right() {
    let app = Client::public(1);
    let answer = refreshed("review22-sessions-right", &app, 60 * DAY, 0);
    assert_eq!(answer, kept());
}

/// A post is made, and the clock is then set back a little, as one that ran
/// fast is when it learns the time. Nothing is started again.
#[test]
fn an_app_dated_ahead_signs_no_other_out_when_the_clock_is_set_back_a_little() {
    let server = start("review22-sessions-step");
    let app = Client::public(1);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    let other = Client {
        id: "https://other.example.com/client.json".into(),
        ..Client::public(9)
    };
    other.sign_in(&server, SCOPE);
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let moved = db
        .execute(
            "UPDATE oauth_session SET created = created + ?1, refreshed = refreshed + ?1,
                 expires = expires + ?1 WHERE client_id = ?2",
            (60 * DAY, &other.id),
        )
        .unwrap();
    assert_eq!(moved, 1);
    let ask = |access: &str| {
        let whoami = "com.atproto.server.getSession";
        app.call(&server, access, "GET", whoami, "", "").error()
    };
    assert_eq!(ask(&tokens.access), kept());
    let now = i64::try_from(oauth_support::now()).unwrap() * 1_000_000;
    let events = db
        .execute(
            "UPDATE event SET time = ?1 WHERE seq = (SELECT max(seq) FROM event)",
            [now + 20 * 1_000_000],
        )
        .unwrap();
    assert_eq!(events, 1);
    assert_eq!(ask(&tokens.access), kept());
    assert_eq!(app.refresh(&server, &tokens.refresh).error(), kept());
}
