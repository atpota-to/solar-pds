//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! The session of an app with a key ends when it has not been refreshed for
//! ninety days. A refresh that repeats one whose answer was lost is answered
//! with the same tokens again, and nothing of it is written down: not that
//! the app came for tokens that day. So the ninety days go on from the
//! refresh nobody heard the answer to, and an app that came back fifty days
//! after that, was given tokens and used them, is signed out fifty days
//! later.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::*;

const SCOPE: &str = "atproto repo:app.bsky.feed.post";

/// Makes every session older by so many days.
fn grow_old(server: &Server, days: i64) {
    rusqlite::Connection::open(&server.path)
        .unwrap()
        .execute(
            "UPDATE oauth_session SET created = created - ?1, refreshed = refreshed - ?1,
                 expires = expires - ?1, key_checked = key_checked - ?1",
            [days * 86_400 * 1_000_000],
        )
        .unwrap();
}

/// What an app that is used every fifty days is told on its third visit, if
/// the answer to its first refresh got to it or was lost.
fn third_visit(name: &str, lost: bool) -> (u16, String) {
    let server = start(name);
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    let mut tokens = app.sign_in(&server, SCOPE);
    let answer = app.refresh(&server, &tokens.refresh).tokens();
    if !lost {
        tokens = answer;
    }
    grow_old(&server, 50);
    let tokens = app.refresh(&server, &tokens.refresh).tokens();
    let me = "com.atproto.server.getSession";
    let used = app.call(&server, &tokens.access, "GET", me, "", "");
    assert_eq!(used.status, 200, "{}", used.text());
    grow_old(&server, 50);
    app.refresh(&server, &tokens.refresh).error()
}

#[test]
fn an_app_used_every_fifty_days_stays_signed_in() {
    assert_eq!(third_visit("thief-idle", false), (200, String::new()));
}

#[test]
fn an_app_used_every_fifty_days_stays_signed_in_though_one_answer_was_lost() {
    assert_eq!(third_visit("thief-idle-lost", true), (200, String::new()));
}
