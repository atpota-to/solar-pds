//! Review of 4f3ff35. Rules that hold and that no test held in the server.
//!
//! How late it is for a session is reckoned in `crates/oauth` (`Hour`), and
//! the tests there hold it. That the server asks it is another matter. With
//! each of these changed, one at a time, every other test in the repository
//! passes:
//!
//! - `exchanged` in `desk.rs` judges a refresh by `hour.now` and not by
//!   `hour.for_session`, or gives that a recall of nothing;
//! - `hour` in `memory.rs` says that the clock is never behind;
//! - `oauth_auth` in `auth.rs` asks as if it were not, or as if the session had
//!   been given tokens this moment, or says that the token is of the newest
//!   generation there could be.
//!
//! The first two undo the mend of a commit made while the clock was a year
//! ahead (cb5ee43): on a box that is started every morning, a session of two
//! weeks goes on for as long as the app comes. Until 66776ac the store's own
//! test held that, and it asks the rules now, with the store played by a
//! number.
//!
//! The controls are the same sessions with more time left, and the tokens
//! that are still good.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, ORIGIN, Server, Tokens, now, start, thumbprint};
use solarpds_oauth::tokens::{Access, SessionId};
use std::time::Duration;

const SCOPE: &str = "atproto repo:app.bsky.feed.post";
const SECOND: i64 = 1_000_000;
const DAY: i64 = 24 * 3600 * SECOND;

/// The one session's id.
fn session(server: &Server) -> SessionId {
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let id = db.query_row("SELECT id FROM oauth_session", [], |row| row.get(0));
    SessionId::from_bytes(id.unwrap())
}

/// An access token of this server's for the session, good for twenty-five
/// minutes from its last refresh.
fn access(server: &Server, app: &Client, generation: u32) -> String {
    let session = session(server);
    let row = server.store().oauth_session(session.as_bytes()).unwrap();
    let issued = row.unwrap().refreshed / 1_000_000;
    let token = server.kept().access(&Access {
        session,
        generation,
        issuer: ORIGIN.into(),
        audience: "did:web:pds.test".into(),
        did: DID.into(),
        jkt: thumbprint(&app.key),
        issued,
        expires: issued + 25 * 60,
    });
    token.unwrap()
}

fn ask(server: &Server, app: &Client, access: &str) -> (u16, String) {
    let whoami = "com.atproto.server.getSession";
    app.call(server, access, "GET", whoami, "", "").error()
}

/// A box that made its last commit with the clock a year ahead, started
/// again on some later morning, three seconds ago. Its one session was last
/// refreshed ten days after that commit, by the time the box went by, and
/// ends so many seconds later.
fn morning(name: &str, app: &Client, left: i64) -> (Server, Tokens) {
    let mut server = start(name);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let written = i64::try_from(now()).unwrap() * SECOND + 365 * DAY;
    let events = "UPDATE event SET time = ?1 WHERE seq = (SELECT max(seq) FROM event)";
    assert_eq!(db.execute(events, [written]).unwrap(), 1);
    let refreshed = written + 10 * DAY;
    let moved = db
        .execute(
            "UPDATE oauth_session SET created = ?1, refreshed = ?2, expires = ?3",
            [written - 4 * DAY, refreshed, refreshed + left * SECOND],
        )
        .unwrap();
    assert_eq!(moved, 1);
    server.restart();
    std::thread::sleep(Duration::from_secs(3));
    (server, tokens)
}

#[test]
fn a_session_ends_in_its_time_on_a_box_whose_clock_was_once_ahead() {
    let app = Client::public(1);
    let (server, tokens) = morning("review23-truth-ends", &app, 2);
    let answer = app.refresh(&server, &tokens.refresh).error();
    assert_eq!(answer, (400, "invalid_grant".into()));
}

#[test]
fn so_do_its_access_tokens() {
    let app = Client::public(1);
    let (server, _) = morning("review23-truth-ends-access", &app, 2);
    let answer = ask(&server, &app, &access(&server, &app, 1));
    assert_eq!(answer, (401, "invalid_token".into()));
}

#[test]
fn control_a_session_with_time_left_goes_on_there() {
    let app = Client::public(1);
    let (server, tokens) = morning("review23-truth-goes-on", &app, 3600);
    let answer = ask(&server, &app, &access(&server, &app, 1));
    assert_eq!(answer, (200, String::new()));
    let answer = app.refresh(&server, &tokens.refresh).error();
    assert_eq!(answer, (200, String::new()));
}

/// An app signs in and refreshes twice, and each of its three tokens is good:
/// the server gave them all a moment ago. When it is started again it does not
/// know that of the first, and only the last two are taken. So it is where the
/// clock was twenty days ahead meanwhile and is right now, though all three
/// say then that they are good for weeks.
#[test]
fn of_an_apps_tokens_only_the_last_two_are_taken_unless_the_others_are_known_to_be_new() {
    let mut server = start("review23-truth-last-two");
    let app = Client::public(1);
    app.publish(&server.world, SCOPE);
    let mut tokens = app.sign_in(&server, SCOPE);
    for _ in 0..2 {
        tokens = app.refresh(&server, &tokens.refresh).tokens();
    }
    let taken = |server: &Server| {
        [1, 2, 3].map(|generation| ask(server, &app, &access(server, &app, generation)).0)
    };
    assert_eq!(taken(&server), [200, 200, 200]);
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let ahead = "UPDATE oauth_session SET created = created + ?1, refreshed = refreshed + ?1,
             expires = expires + ?1";
    assert_eq!(db.execute(ahead, [20 * DAY]).unwrap(), 1);
    assert_eq!(taken(&server), [200, 200, 200]);
    server.restart();
    assert_eq!(taken(&server), [401, 200, 200]);
    assert_eq!(db.execute(ahead, [-20 * DAY]).unwrap(), 1);
    assert_eq!(taken(&server), [401, 200, 200]);
}
