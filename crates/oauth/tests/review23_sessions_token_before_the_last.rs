//! Review of 4f3ff35. What is said here was so there, and is mended since.
//!
//! docs/oauth.md: an access token lasts 25 minutes, and one from before a
//! refresh is good until its own end. In a session that is dated ahead of the
//! clock, by up to a month, nothing grows older until the clock has caught
//! up, so that no token's own end ever comes. The change ends them all once
//! the session was last given any 25 minutes ago, and refuses those older
//! than the one before the last. The one before the last is judged by when
//! the last was given, and not by when it was given itself.
//!
//! So one that has run out, and was refused for it, is good again as soon as
//! the app has refreshed: for 25 minutes more, after three days here and for
//! as long as the clock was once ahead. And one of an app that refreshes when
//! its last is about to run out is good for nearly twice as long as it says.
//! It is of use only to someone who has a copy of one and of the app's key,
//! and for them it is what the 25 minutes are there to stop.
//!
//! These go by the rules alone. A server's own time cannot be moved from
//! here, so what it does with each request is written out.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    Hour, Look, RefreshBrought, Row, Seen, Verdict, access_is_over, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;

const SECOND: u64 = 1_000_000;
const MINUTE: u64 = 60 * SECOND;
const DAY: u64 = 24 * 60 * MINUTE;
/// The time it is when the clock has been put right.
const NOW: u64 = 1_798_000_000 * SECOND;

/// An app that was signed in to while the clock was so far ahead, on a server
/// that has been up for an hour. The clock has been put right. Times are in
/// minutes from then.
struct App {
    row: Row<'static>,
    seen: Seen,
}

const ID: SessionId = SessionId::from_bytes([7; 16]);

/// What the server's own time is, in milliseconds.
fn up(at: u64) -> u64 {
    (60 + at) * 60_000
}

fn hour(at: u64) -> Hour {
    Hour {
        now: NOW + at * MINUTE,
        behind: false,
    }
}

impl App {
    fn signed_in(ahead: u64) -> Self {
        let then = NOW + ahead - 30 * MINUTE;
        let mut seen = Seen::new();
        seen.gave(ID, 1, up(0) - 30 * 60_000);
        let row = Row {
            client_id: "client",
            jkt: Some("key"),
            redirect_uri: None,
            challenge: None,
            refreshes: true,
            generation: 1,
            brought: 0,
            created: then,
            refreshed: then,
            expires: session_end(then, false),
            key_checked: None,
        };
        Self { row, seen }
    }

    /// The access token it is given: its generation, and until when it is
    /// good, in seconds. This is what `desk.rs` does.
    fn refresh(&mut self, at: u64) -> (u32, u64) {
        let recall = self.seen.recall(&ID, up(at));
        let brought = RefreshBrought {
            client_id: "client",
            jkt: "key",
            generation: self.row.generation,
            replayed_proof: false,
            look: Look::Nothing,
        };
        let now = hour(at).for_session(self.row.refreshed, &recall);
        let verdict = judge_refresh(&self.row, &brought, recall, true, now);
        let Verdict::Move(change, grant) = verdict else {
            panic!("not refreshed: {verdict:?}");
        };
        self.row.generation = change.generation;
        self.row.brought = change.brought;
        self.row.refreshed = change.refreshed;
        self.seen.gave(ID, grant.generation, up(at));
        (grant.generation, grant.issued + grant.expires_in())
    }

    /// Whether the server takes the token. This is what `respond/auth.rs`
    /// does.
    fn takes(&mut self, token: (u32, u64), at: u64) -> bool {
        let recall = self.seen.recall(&ID, up(at));
        !access_is_over(&self.row, token.0, token.1, &recall, hour(at))
    }
}

/// Whether an access token is taken when it is given, 26 minutes on, and once
/// more after the app was closed for three days and has refreshed.
fn before_and_after(ahead: u64) -> [bool; 3] {
    let mut app = App::signed_in(ahead);
    let token = app.refresh(0);
    let taken = [app.takes(token, 0), app.takes(token, 26)];
    app.refresh(3 * 24 * 60);
    [taken[0], taken[1], app.takes(token, 3 * 24 * 60 + 1)]
}

/// For how many minutes an access token is taken, if the app refreshes when
/// it is 24 minutes old.
fn minutes_good_for(ahead: u64) -> u64 {
    let mut app = App::signed_in(ahead);
    let token = app.refresh(0);
    (0..)
        .find(|at| {
            if *at == 24 {
                app.refresh(*at);
            }
            !app.takes(token, *at)
        })
        .unwrap()
}

#[test]
fn a_token_that_has_run_out_is_not_good_again_after_a_refresh_in_a_session_dated_ahead() {
    assert_eq!(before_and_after(20 * DAY), [true, false, false]);
}

#[test]
fn a_token_from_before_a_refresh_is_good_for_25_minutes_in_a_session_dated_ahead() {
    assert_eq!(minutes_good_for(20 * DAY), 25);
}

/// The control: nor is it in any other session.
#[test]
fn a_token_that_has_run_out_is_not_good_again_after_a_refresh_in_any_other() {
    assert_eq!(before_and_after(0), [true, false, false]);
    assert_eq!(before_and_after(60 * DAY), [true, false, false]);
}

/// The control: so it is where the clock was right all along, and where it
/// was too far ahead to be believed.
#[test]
fn a_token_from_before_a_refresh_is_good_for_25_minutes_in_any_other() {
    assert_eq!(minutes_good_for(0), 25);
    assert_eq!(minutes_good_for(60 * DAY), 25);
}
