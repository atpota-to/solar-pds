//! Review of cb3dde4. An access token given while the clock was ahead was good
//! once more when the right clock came to the hour it was dated by, though it
//! had run out long ago and been refused ever since. It is mended since.
//!
//! `access_is_over` refused a token from before the one that was brought last
//! only where that token, or its session, was dated ahead of the clock. When
//! the clock got to that date neither was ahead any more, and by its date the
//! token had its 25 minutes still to come. What was left to refuse it was how
//! long ago the session was last given the one that it brought. That is less
//! than 25 minutes for some half a minute after each refresh of an app that
//! refreshes when its token is about to run out, for as long as it takes of an
//! app that comes twice within 25 minutes, and from the start for a server
//! that has just been started.
//!
//! In a session dated more than a month ahead it was not one token. Once the
//! clock is within a month of its row, all that it is given has that one date,
//! so all of them, a month's, were good again together.
//!
//! It was of use only to someone who has a copy of one and of the app's key,
//! and for them it was what the 25 minutes are there to stop. A token from
//! before the one that was brought last is refused now, whatever its date,
//! unless the server remembers that it gave it less than 25 minutes ago.
//! `review25_code_several_at_once.rs` has why it is not refused always.
//!
//! These go by the rules alone. A server's own time cannot be moved from
//! here, so what `desk.rs` and `respond/auth.rs` do with each request is
//! written out.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    Hour, Look, RefreshBrought, Row, Seen, Verdict, access_is_over, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;

const SECOND: u64 = 1_000_000;
/// Times below are in seconds from when the clock was put right.
const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const NOW: u64 = 1_798_000_000;

const ID: SessionId = SessionId::from_bytes([7; 16]);

/// An access token: its generation, and until when it says it is good.
type Token = (u32, u64);

/// An app that was signed in to while the clock was so far ahead, on a server
/// that has been up for an hour. The clock was put right at once.
struct App {
    row: Row<'static>,
    seen: Seen,
    /// When the server was last started.
    began: i64,
}

fn hour(at: u64) -> Hour {
    Hour {
        now: (NOW + at) * SECOND,
        behind: false,
    }
}

impl App {
    fn signed_in(ahead: u64) -> (Self, Token) {
        let then = (NOW + ahead) * SECOND;
        let mut app = Self {
            row: Row {
                client_id: "client",
                jkt: Some("key"),
                redirect_uri: None,
                challenge: None,
                refreshes: true,
                generation: 1,
                brought: 0,
                created: then,
                refreshed: then,
                expires: session_end(then, true),
                key_checked: Some(then),
            },
            seen: Seen::new(),
            began: -3600,
        };
        let up = app.up(0);
        app.seen.gave(ID, 1, 0, up);
        (app, (1, NOW + ahead + 25 * MINUTE))
    }

    /// The server's own time, in milliseconds.
    fn up(&self, at: u64) -> u64 {
        u64::try_from(i64::try_from(at).unwrap() - self.began).unwrap() * 1000
    }

    /// The app brings its refresh token, and is given another.
    fn refresh(&mut self, at: u64) -> Token {
        let recall = self.seen.recall(&ID, self.up(at));
        let brought = RefreshBrought {
            client_id: "client",
            jkt: "key",
            generation: self.row.generation,
            replayed_proof: false,
            look: Look::There,
        };
        let now = hour(at).for_session(self.row.refreshed, &recall);
        let verdict = judge_refresh(&self.row, &brought, recall, true, now);
        let Verdict::Move(change, grant) = verdict else {
            panic!("not refreshed: {verdict:?}");
        };
        self.row.generation = change.generation;
        self.row.brought = change.brought;
        self.row.refreshed = change.refreshed;
        self.row.key_checked = change.key_checked;
        let up = self.up(at);
        self.seen.gave(ID, change.generation, change.brought, up);
        (grant.generation, grant.expires)
    }

    /// The server is started again.
    fn restart(&mut self, at: u64) {
        self.seen = Seen::new();
        self.began = i64::try_from(at).unwrap();
    }

    fn takes(&self, token: Token, at: u64) -> bool {
        let recall = self.seen.recall(&ID, self.up(at));
        token.1 > NOW + at && !access_is_over(&self.row, token.0, token.1, &recall, hour(at))
    }
}

/// For how many seconds a token is taken that is more than 25 minutes old. It
/// was given while the clock was so far ahead, and the app has refreshed
/// every so many seconds since.
fn seconds_too_long(ahead: u64, every: u64) -> u64 {
    let (mut app, first) = App::signed_in(ahead);
    let mut next = every;
    let mut taken = 0;
    for at in 0..ahead + HOUR {
        if at == next {
            app.refresh(at);
            next += every;
        }
        taken += u64::from(at > 25 * MINUTE && app.takes(first, at));
    }
    taken
}

#[test]
fn a_token_that_ran_out_is_not_good_again_when_the_clock_comes_to_its_date() {
    assert_eq!(seconds_too_long(3 * HOUR, 10 * MINUTE), 0);
}

/// The same where the app refreshes when its token has half a minute left, as
/// the reference's client does.
#[test]
fn nor_is_it_for_the_moment_after_a_refresh_that_comes_every_24_minutes_and_a_half() {
    assert_eq!(seconds_too_long(3 * DAY, 24 * MINUTE + 30), 0);
}

/// The same where the server has just been started: then nothing is known of
/// when any was given.
#[test]
fn nor_is_it_when_the_server_was_started_again_just_before() {
    let (mut app, first) = App::signed_in(3 * HOUR);
    for n in 1..=7 {
        app.refresh(n * 24 * MINUTE);
    }
    app.restart(3 * HOUR - MINUTE);
    assert!(!app.takes(first, 3 * HOUR - 1), "a moment before its date");
    assert!(!app.takes(first, 3 * HOUR + 1), "a moment after it");
}

/// Forty days ahead, and thirty of them, once a day: how many tokens that are
/// more than a day old are taken when the clock gets to where they are dated.
#[test]
fn nor_are_all_the_tokens_of_a_month_at_once() {
    let (mut app, _) = App::signed_in(40 * DAY);
    let mut tokens = Vec::new();
    for day in 1..40 {
        tokens.push(app.refresh(day * DAY));
    }
    // The app comes twice more, ten minutes apart, as the date is reached.
    app.refresh(40 * DAY);
    app.refresh(40 * DAY + 10 * MINUTE);
    let at = 40 * DAY + 11 * MINUTE;
    let taken = tokens.iter().filter(|token| app.takes(**token, at)).count();
    assert_eq!(taken, 0);
}

/// The control: in a session that was never dated ahead it is over when it is
/// 25 minutes old and stays so.
#[test]
fn control_a_token_dated_right_is_never_good_again() {
    assert_eq!(seconds_too_long(0, 10 * MINUTE), 0);
    let (mut app, first) = App::signed_in(0);
    app.refresh(10 * MINUTE);
    assert!(app.takes(first, 10 * MINUTE + 1));
    for n in 3..30 {
        app.refresh(n * 10 * MINUTE);
        assert!(!app.takes(first, n * 10 * MINUTE + 1), "{n}");
    }
}

/// The other control: in one dated ahead it is refused until its date comes.
#[test]
fn control_a_token_dated_ahead_is_refused_until_the_clock_comes_to_its_date() {
    let (mut app, first) = App::signed_in(3 * HOUR);
    assert!(app.takes(first, 24 * MINUTE));
    for at in 1..3 * HOUR {
        if at % (10 * MINUTE) == 0 {
            app.refresh(at);
        }
        assert!(at < 25 * MINUTE || !app.takes(first, at), "{at}");
    }
}
