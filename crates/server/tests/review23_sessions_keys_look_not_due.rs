//! Review of 4f3ff35. What is said here was so there, and is mended since.
//!
//! The time it is for a session is now said by its own row where the clock is
//! behind the newest post, and `judge_refresh` goes by that. Whether the
//! app's document has to be read again before is asked by another time: that
//! of the newest post alone (`memory.time` in `desk.rs`). At 58add5f the two
//! were one. They part when the server is started again: the one begins at
//! the post each time, and the other goes on from the session's last refresh.
//!
//! So an app with a key can be told that its keys have not been readable for
//! three days when nobody has tried to read them. A post was once made while
//! the clock was some weeks ahead, and the clock was put right. The box runs
//! by day and is off at night. By the post's time it is never more than a few
//! hours since the app's document was read, so it is not read. By the
//! session's own time the hours of all the days add up, and after 72 of them
//! every refresh is a 503. The app is stopped, but for the first 25 minutes
//! after each start, until the clock has caught up with that post or the box
//! happens to stay up long enough.
//!
//! The dates are put in the store here. With the reference's client, the
//! server's clocks moved and six hours of sun a day it is day 14.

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

/// What an app with a key is told when it refreshes on a server that has just
/// been started again, where the newest post is dated 90 days ahead. The app
/// was signed in to, and its document read, `read` hours after that post, and
/// it last refreshed `used` hours of the server's running later. The second
/// thing said is whether its document was asked for.
fn refreshed(name: &str, read: i64, used: i64) -> ((u16, String), bool) {
    let mut server = start(name);
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    let post = i64::try_from(now()).unwrap() * 1_000_000 + 90 * DAY;
    let signed_in = post + read * HOUR;
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let dated = db
        .execute(
            "UPDATE oauth_session SET created = ?1, key_checked = ?1, refreshed = ?2,
                 expires = ?1 + ?3",
            (signed_in, signed_in + used * HOUR, 730 * DAY),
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
    server.world.asked();
    let answer = app.refresh(&server, &tokens.refresh).error();
    (answer, !server.world.asked().is_empty())
}

fn kept() -> (u16, String) {
    (200, String::new())
}

#[test]
fn an_app_with_a_key_goes_on_though_the_box_is_off_at_night_and_a_post_is_dated_ahead() {
    let (answer, asked) = refreshed("review23-sessions-look", 1, 80);
    assert_eq!(answer, kept(), "its document was asked for: {asked}");
}

/// The control: so it does in its first days.
#[test]
fn an_app_with_a_key_goes_on_in_its_first_days() {
    let (answer, _) = refreshed("review23-sessions-look-early", 1, 60);
    assert_eq!(answer, kept());
}

/// The other control: and later too, where it was signed in to so long after
/// the start that by the post's time its document is due to be read.
#[test]
fn an_app_with_a_key_goes_on_where_its_document_is_read_again() {
    let (answer, asked) = refreshed("review23-sessions-look-due", 7, 80);
    assert_eq!((answer, asked), (kept(), true));
}
