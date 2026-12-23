//! Review of 1383651. What is said here was so there, and is mended since:
//! the token from before is timed by when the session was last given that one
//! (`Recall::brought_ago`), and not by any that went astray after it.
//!
//! In a session dated ahead of the clock, by up to a month,
//! no token's own end ever comes. An access token that had run out there, and
//! was refused for it, was good again as soon as the app refreshed. The commit
//! before times the tokens from before a refresh by when the session was last
//! given one of those (`Recall::earlier_ago`), so that it is not.
//!
//! It still is if the answer to that refresh is lost and the app asks again
//! after a minute, as one on Wi-Fi does. The session is then given two
//! generations, one after the other. The one that was lost counts as one from
//! before the refresh and was given just now, so all that came before it are
//! as young as it is: among them the token the app had for its last 25 minutes
//! days ago. `row.brought` is that token's generation, so that rule does not
//! refuse it either. It is good for 25 minutes from the lost answer, and for as
//! long as answers are lost.
//!
//! docs/oauth.md has it to the letter, "one from before a refresh once it is
//! that long since the last of those was given", and says elsewhere that an
//! access token lasts 25 minutes and is good until its own end. It is of use
//! only to someone who has a copy of the token and of the app's key.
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
/// Three days, in minutes.
const THREE_DAYS: u64 = 3 * 24 * 60;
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
        seen.gave(ID, 1, 0, up(0) - 30 * 60_000);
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

    /// The access token it is given for the refresh token of `generation`:
    /// its generation, and until when it is good, in seconds. This is what
    /// `desk.rs` does.
    fn refresh(&mut self, generation: u32, at: u64) -> (u32, u64) {
        let recall = self.seen.recall(&ID, up(at));
        let brought = RefreshBrought {
            client_id: "client",
            jkt: "key",
            generation,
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
        self.seen
            .gave(ID, change.generation, change.brought, up(at));
        (grant.generation, grant.issued + grant.expires_in())
    }

    /// Whether the server takes the token. This is what `respond/auth.rs`
    /// does.
    fn takes(&mut self, token: (u32, u64), at: u64) -> bool {
        let recall = self.seen.recall(&ID, up(at));
        let taken = !access_is_over(&self.row, token.0, token.1, &recall, hour(at));
        if taken {
            self.seen.note(ID, token.0);
        }
        taken
    }
}

/// Whether an access token is taken when it is given, 26 minutes on, and once
/// more after the app was closed for three days and has refreshed. If `lost`,
/// the first answer to that did not arrive, and the app asked again two
/// minutes later.
fn before_and_after(ahead: u64, lost: bool) -> [bool; 3] {
    let mut app = App::signed_in(ahead);
    let token = app.refresh(1, 0);
    let taken = [app.takes(token, 0), app.takes(token, 26)];
    app.refresh(token.0, THREE_DAYS);
    if lost {
        app.refresh(token.0, THREE_DAYS + 2);
    }
    [taken[0], taken[1], app.takes(token, THREE_DAYS + 3)]
}

#[test]
fn a_token_that_has_run_out_is_not_good_again_after_a_lost_answer_in_a_session_dated_ahead() {
    assert_eq!(before_and_after(20 * DAY, true), [true, false, false]);
}

/// The control: nor is it where the answer arrived.
#[test]
fn a_token_that_has_run_out_is_not_good_again_after_an_answer_that_arrived() {
    assert_eq!(before_and_after(20 * DAY, false), [true, false, false]);
}

/// The other control: nor after a lost one in any other session.
#[test]
fn a_token_that_has_run_out_is_not_good_again_after_a_lost_answer_in_any_other() {
    assert_eq!(before_and_after(0, true), [true, false, false]);
    assert_eq!(before_and_after(60 * DAY, true), [true, false, false]);
}

/// And what must not be lost with it: a page that still has the token from
/// before, or the one that went astray and came late after all, goes on with
/// it until it is 25 minutes old. In a session dated ahead, where no token's
/// own end comes, one that went astray is timed by the last one given in its
/// place, here two minutes later.
#[test]
fn the_tokens_from_before_a_lost_answer_are_good_until_they_are_25_minutes_old() {
    for ahead in [0, 20 * DAY, 60 * DAY] {
        let mut app = App::signed_in(ahead);
        let token = app.refresh(1, 0);
        let astray = app.refresh(token.0, 20);
        app.refresh(token.0, 22);
        assert!(app.takes(token, 24), "{ahead}");
        assert!(app.takes(astray, 44), "{ahead}");
        assert!(!app.takes(astray, 47), "{ahead}");
    }
}
