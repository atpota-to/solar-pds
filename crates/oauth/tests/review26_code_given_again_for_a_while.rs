//! Review of b963b42. An access token that was given a second ago was refused,
//! where the server had given that generation before, more than some fifteen
//! minutes ago, and the app had refreshed twice since. It is mended since.
//!
//! `Seen` noted when it gave out a generation that was higher than any before,
//! and not when it gave the same one again (`Verdict::Again`). A refresh token
//! that comes within a minute of the last answer to it gets the same
//! generation again, and each time the minute starts anew. So an app whose
//! answers are lost, and that asks every 45 seconds, is given one generation
//! for as long as that lasts. When it got it at last, the note of it was as
//! old as the first try. If the app then refreshed twice more at once, as it
//! does when a page asks for three things and is told each time that its token
//! has run out, the note was let go of or past its 25 minutes, and the token
//! from a moment ago was taken for an old one. What is given again is noted
//! now as well.
//!
//! On the whole server the reference's client was signed out by it, 5 times of
//! 5: signed in with the clock two hours behind, a refresh nine minutes later
//! when it was put an hour nearer, then put right, 17 minutes of answers lost,
//! and three things at once with the first one's second try held up. With 5
//! minutes of them it never was, nor with 17 at cb3dde4. It took all of that
//! together, so it would have been rare.
//!
//! These go by the rules alone. What `desk.rs` and `respond/auth.rs` do with
//! each request is written out.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    Hour, Look, RefreshBrought, Row, Seen, Verdict, access_is_over, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;

const ID: SessionId = SessionId::from_bytes([7; 16]);
/// Times are in milliseconds since the server started, which is when the app
/// was signed in to.
const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
/// When that was, in milliseconds since 1970. The clock is right throughout.
const NOW: u64 = 1_798_000_000_000;

/// An access token: its generation, and until when it says it is good, in
/// seconds since 1970.
type Token = (u32, u64);

struct App {
    row: Row<'static>,
    seen: Seen,
}

fn hour(at: u64) -> Hour {
    Hour {
        now: (NOW + at) * 1000,
        behind: false,
    }
}

impl App {
    fn signed_in() -> Self {
        let then = NOW * 1000;
        let mut seen = Seen::new();
        seen.gave(ID, 1, 0, 0);
        Self {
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
                expires: session_end(then, false),
                key_checked: None,
            },
            seen,
        }
    }

    /// The app brings the refresh token of `generation`.
    fn refresh(&mut self, generation: u32, at: u64) -> Token {
        let recall = self.seen.recall(&ID, at);
        let brought = RefreshBrought {
            client_id: "client",
            jkt: "key",
            generation,
            replayed_proof: false,
            look: Look::Nothing,
        };
        let now = hour(at).for_session(self.row.refreshed, &recall);
        let grant = match judge_refresh(&self.row, &brought, recall, true, now) {
            Verdict::Move(change, grant) => {
                self.row.generation = change.generation;
                self.row.brought = change.brought;
                self.row.refreshed = change.refreshed;
                grant
            }
            Verdict::Again(grant) => grant,
            verdict => panic!("not refreshed: {verdict:?}"),
        };
        self.seen
            .gave(ID, self.row.generation, self.row.brought, at);
        (grant.generation, grant.expires)
    }

    fn takes(&self, (generation, ends): Token, at: u64) -> bool {
        let recall = self.seen.recall(&ID, at);
        !access_is_over(&self.row, generation, ends, &recall, hour(at))
    }
}

/// An app that has been signed in to for nine minutes refreshes, and the answer
/// is lost. It asks again every 45 seconds for so many minutes. Then it has
/// the answer, and refreshes twice more within the second. Returns the app, the
/// token that was in that answer and when it was given.
fn after_answers_lost_for(minutes: u64) -> (App, Token, u64) {
    let mut app = App::signed_in();
    let mut at = 9 * MINUTE;
    let end = at + minutes * MINUTE;
    let mut token = app.refresh(1, at);
    while at < end {
        at += 45 * SECOND;
        token = app.refresh(1, at);
    }
    assert_eq!(token.0, 2, "the same generation all along");
    assert!(app.takes(token, at));
    app.refresh(2, at + 300);
    app.refresh(3, at + 600);
    (app, token, at)
}

#[test]
fn a_token_given_a_second_ago_is_taken_though_the_same_was_first_given_17_minutes_ago() {
    let (app, token, given) = after_answers_lost_for(17);
    assert!(app.takes(token, given + SECOND), "a second old and refused");
}

/// What docs/oauth.md says, under "where it differs from the reference", is
/// ten.
#[test]
fn a_token_that_was_first_given_ten_minutes_before_is_good_for_nine_minutes_more() {
    let (app, token, given) = after_answers_lost_for(10);
    assert!(app.takes(token, given + SECOND));
    assert!(
        app.takes(token, given + 9 * MINUTE),
        "nine minutes old and refused"
    );
}

/// The control: where the answers were lost for a few minutes only.
#[test]
fn control_a_token_that_was_first_given_four_minutes_before_is_good_for_nine_minutes_more() {
    let (app, token, given) = after_answers_lost_for(4);
    assert!(app.takes(token, given + SECOND));
    assert!(app.takes(token, given + 9 * MINUTE));
}

/// The other control: whatever is mended, it is over when it is 25 minutes old.
#[test]
fn control_it_is_over_25_minutes_after_it_was_given_last() {
    for minutes in [4, 10, 17] {
        let (app, token, given) = after_answers_lost_for(minutes);
        assert!(!app.takes(token, given + 25 * MINUTE));
    }
}
