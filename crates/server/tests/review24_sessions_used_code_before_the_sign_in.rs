//! Review of 1383651. What is said here was so there, and is mended since:
//! a code that was used is as old as its session has got, wherever the clock
//! is.
//!
//! A code that was used ends its session if it comes again
//! within ten minutes, and is only refused after that. The commit before says
//! that with the clock behind, and nothing posted since the sign-in, a code
//! from days ago was new again at each start, and that one that was used is
//! now as old as its session has got.
//!
//! That is so only where the clock is behind the newest post. `Hour::for_code`
//! asks the session's row where `behind` is true, and `behind` is about that
//! post. A board can also wake with a clock that is past the last post and
//! before the sign-in: at the day its system was built, or at the last hour
//! that was written down. Then the code is dated later than the clock, which
//! makes it no time old, though the row says that the app has refreshed for
//! days since. Whoever finds the code in a browser's history signs that person
//! out with it, with no key and no verifier, until the clock is right. It was
//! so at 58add5f and at 4f3ff35 too.
//!
//! docs/oauth.md said that this is left for an app that never refreshed, and
//! for a sign-in made while the clock was ahead. This app refreshed, and
//! signed in under a right clock.
//!
//! The clock here is the true one, so the store is dated later than it by as
//! much as the board's would be behind. The same with the clocks moved, and
//! the dates left alone, says the same.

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
/// it was signed in with five days ago, which it has refreshed in ever since.
/// The server has just been started. Its clock says an hour that is so many
/// days before the sign-in. The last post was made ten days before that.
fn after_a_stranger(name: &str, back: i64) -> (u16, String) {
    let mut server = start(name);
    let app = Client::public(1);
    app.publish(&server.world, SCOPE);
    let code = server.approve(&app, SCOPE);
    let tokens = app.exchange(&server, &code).tokens();
    let clock = i64::try_from(now()).unwrap() * 1_000_000;
    let signed_in = clock + back * DAY;
    let db = rusqlite::Connection::open(&server.path).unwrap();
    let dated = db
        .execute(
            "UPDATE oauth_session SET created = ?1, refreshed = ?1 + ?2, expires = ?1 + ?3",
            (signed_in, 5 * DAY, 14 * DAY),
        )
        .unwrap();
    assert_eq!(dated, 1);
    let last_post = signed_in - 10 * DAY;
    let events = "UPDATE event SET time = ?1";
    assert!(db.execute(events, [last_post]).unwrap() > 0);
    // A commit is dated by its revision, above ten bits of something else.
    let commits = "UPDATE account SET rev = ?1 << 10";
    assert_eq!(db.execute(commits, [last_post]).unwrap(), 1);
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
fn a_code_from_five_days_ago_signs_nobody_out_where_the_clock_is_a_day_before_the_sign_in() {
    let answer = after_a_stranger("review24-sessions-code-before", 1);
    assert_eq!(answer, kept());
}

/// The control: nor does it where the clock is further behind, and before the
/// last post as well.
#[test]
fn a_code_from_five_days_ago_signs_nobody_out_where_the_clock_is_before_the_last_post_too() {
    let answer = after_a_stranger("review24-sessions-code-further", 11);
    assert_eq!(answer, kept());
}

/// The other control: nor where the clock is right.
#[test]
fn a_code_from_five_days_ago_signs_nobody_out_where_the_clock_is_right() {
    let answer = after_a_stranger("review24-sessions-code-right", -5);
    assert_eq!(answer, kept());
}
