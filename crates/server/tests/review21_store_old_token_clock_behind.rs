//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! docs/oauth.md: "Ages are judged by the later of the machine's clock and
//! the newest time in the store, so a board that starts with its clock behind
//! does not take an old token for a new one."
//!
//! It does when the newest thing in the store is something OAuth wrote. The
//! time asked for (`newest_written` in `crates/store/src/oauth.rs`) is that
//! of the newest commit or event. Someone who reads and seldom posts has
//! neither for weeks, while every app of theirs writes the time of its last
//! refresh into its own row every 25 minutes. A board with no clock of its
//! own, started again after that, goes by the last post, and takes an access
//! token that had run out hours before the session it belongs to was last
//! refreshed, though that is written in the very row it looks the session up
//! in.
//!
//! There is another half to it, which these tests do not show and which was
//! measured with a clock that could be set. After the clock had once been two
//! years ahead and something was posted, and the clock was put right, an
//! access token was still taken 300 days later once the server had been
//! started again: every start begins at the time of that post.
//!
//! A token is of no use without the app's key, so what this lets in is
//! mostly the app itself. What is not true is the limit, and the document.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, ORIGIN, Server, now, start, thumbprint};
use solarpds_oauth::tokens::{Access, SessionId};

const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;

/// A server whose clock is two days behind: everything the one session here
/// says of its times is two days on, by which time it had been refreshed.
fn clock_behind(name: &str, app: &Client) -> (Server, SessionId) {
    let mut server = start(name);
    app.sign_in(&server, "atproto");
    let db = rusqlite::Connection::open(&server.path).unwrap();
    db.execute(
        "UPDATE oauth_session SET created = created + ?1, refreshed = refreshed + ?1,
             expires = expires + ?1, generation = 9, brought = 8",
        [i64::try_from(2 * DAY * 1_000_000).unwrap()],
    )
    .unwrap();
    let id: [u8; 16] = db
        .query_row("SELECT id FROM oauth_session", [], |row| row.get(0))
        .unwrap();
    server.restart();
    (server, SessionId::from_bytes(id))
}

/// Asks who it is with a token this server made `ago` seconds before the
/// session was last refreshed, and says how that is answered.
fn ask(server: &Server, app: &Client, session: SessionId, ago: u64) -> (u16, String) {
    let row = server.store().oauth_session(session.as_bytes()).unwrap();
    let refreshed = row.unwrap().refreshed / 1_000_000;
    assert!(refreshed > now() + DAY);
    let issued = refreshed - ago;
    let token = server
        .kept()
        .access(&Access {
            session,
            generation: 8,
            issuer: ORIGIN.into(),
            audience: "did:web:pds.test".into(),
            did: DID.into(),
            jkt: thumbprint(&app.key),
            issued,
            expires: issued + 25 * 60,
        })
        .unwrap();
    let whoami = "com.atproto.server.getSession";
    app.call(server, &token, "GET", whoami, "", "").error()
}

#[test]
fn a_token_that_ran_out_before_its_session_was_last_refreshed_is_refused_whatever_the_clock_says() {
    let app = Client::public(1);
    let (server, session) = clock_behind("review21-store-behind", &app);
    let answer = ask(&server, &app, session, 5 * HOUR);
    assert_eq!(answer, (401, "invalid_token".into()));
}

#[test]
fn it_is_refused_when_a_post_says_how_late_it_is_and_one_that_has_not_run_out_is_taken() {
    let app = Client::public(1);
    let (server, session) = clock_behind("review21-store-behind-control", &app);
    assert_eq!(ask(&server, &app, session, 0), (200, String::new()));
    let db = rusqlite::Connection::open(&server.path).unwrap();
    db.execute(
        "UPDATE event SET time = (SELECT refreshed FROM oauth_session)",
        [],
    )
    .unwrap();
    let answer = ask(&server, &app, session, 5 * HOUR);
    assert_eq!(answer, (401, "invalid_token".into()));
    assert_eq!(ask(&server, &app, session, 0), (200, String::new()));
}
