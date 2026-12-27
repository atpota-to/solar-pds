//! Review of 58add5f. What is said here was so there, and is mended since.
//!
//! It is about the rule that it is never earlier for a session than
//! its last refresh.
//!
//! The check of an access token has the rule, and the exchange of a code does
//! not. Where the clock was ahead when the person pressed Allow and was put
//! right before the app brought its code, a moment later, the app's first
//! token is dated by the clock and judged by the row, which was written by the
//! clock that was ahead. It is over before it is used: the app is signed in,
//! and the first thing it asks is refused with `invalid_token`. One that may
//! refresh does so, and goes on. One that may not has nothing to come back
//! with, and its person has to sign in once more.
//!
//! At 2af7278 there was no such rule, and the first token was good.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, Reply, Server, start};

const SCOPE: &str = "atproto";
const MINUTE: i64 = 60 * 1_000_000;

/// Dates the one session as if the clock had been so far ahead until now.
fn date_ahead(server: &Server, ahead: i64) {
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let moved = db
        .execute(
            "UPDATE oauth_session SET created = created + ?1, refreshed = refreshed + ?1,
                 expires = expires + ?1",
            [ahead],
        )
        .unwrap();
    assert_eq!(moved, 1);
}

/// What an app is told at its first call, where the clock was so far ahead
/// when the person allowed it, and right when it brought its code.
fn first_call(name: &str, ahead: i64) -> Reply {
    let server = start(name);
    let app = Client::public(1);
    app.publish(&server.world, SCOPE);
    let code = server.approve(&app, SCOPE);
    date_ahead(&server, ahead);
    let tokens = app.exchange(&server, &code).tokens();
    app.call(
        &server,
        &tokens.access,
        "GET",
        "com.atproto.server.getSession",
        "",
        "",
    )
}

#[test]
fn an_app_can_use_its_first_token_where_the_clock_was_put_right_after_allow() {
    let reply = first_call("review22-sessions-dead", 60 * MINUTE);
    assert_eq!(reply.error(), (200, String::new()), "{}", reply.text());
}

/// The control: it can where the clock was hardly ahead.
#[test]
fn an_app_can_use_its_first_token_where_the_clock_was_a_little_ahead() {
    let reply = first_call("review22-sessions-alive", 10 * MINUTE);
    assert_eq!(reply.error(), (200, String::new()), "{}", reply.text());
}
