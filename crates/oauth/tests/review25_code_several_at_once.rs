//! Review of cb3dde4. What a mend for an old token must not cost.
//!
//! The first mend for `review25_code_token_good_again_at_its_date.rs` refused
//! every access token from before the one that was brought last. The second
//! reader tried it with the reference's client on a board that starts two
//! hours behind and then learns the time. The tokens given before that have
//! run out all at once. A page that has asked for three things is told so
//! three times, and refreshes for each, one after another. The first of the
//! three tokens was still on its way when the third was given, so it was
//! refused, and an app that has a token refused that it got a moment ago
//! throws its session away. One of ten apps did, and none before that mend.
//!
//! So the server remembers what it gave in the last ten minutes, and takes
//! that. These go by the rules alone, against what was really given and when.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_oauth::session::{
    Hour, Look, RefreshBrought, Row, Seen, Verdict, access_is_over, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;

const ID: SessionId = SessionId::from_bytes([7; 16]);
/// Times are in milliseconds from the start of the story.
const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
/// When that was, in milliseconds since 1970.
const NOW: u64 = 1_798_000_000_000;

/// An access token as it was really given.
#[derive(Clone, Copy)]
struct Token {
    generation: u32,
    ends: u64,
    given: u64,
}

struct App {
    row: Row<'static>,
    seen: Seen,
    /// When the server was last started.
    began: u64,
    tokens: Vec<Token>,
}

fn hour(at: u64) -> Hour {
    Hour {
        now: (NOW + at) * 1000,
        behind: false,
    }
}

impl App {
    /// An app that was signed in to while the clock was so far ahead. It was
    /// put right at once.
    fn signed_in(ahead: u64) -> Self {
        let then = (NOW + ahead) * 1000;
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
                expires: session_end(then, true),
                key_checked: Some(then),
            },
            seen,
            began: 0,
            tokens: vec![Token {
                generation: 1,
                ends: then / 1_000_000 + 25 * 60,
                given: 0,
            }],
        }
    }

    /// The app brings the refresh token of `generation`.
    fn refresh(&mut self, generation: u32, at: u64) {
        let up = at - self.began;
        let recall = self.seen.recall(&ID, up);
        let brought = RefreshBrought {
            client_id: "client",
            jkt: "key",
            generation,
            replayed_proof: false,
            look: Look::There,
        };
        let now = hour(at).for_session(self.row.refreshed, &recall);
        let grant = match judge_refresh(&self.row, &brought, recall, true, now) {
            Verdict::Move(change, grant) => {
                self.row.generation = change.generation;
                self.row.brought = change.brought;
                self.row.refreshed = change.refreshed;
                self.row.key_checked = change.key_checked;
                grant
            }
            Verdict::Again(grant) => grant,
            verdict => panic!("not refreshed: {verdict:?}"),
        };
        self.seen
            .gave(ID, self.row.generation, self.row.brought, up);
        self.tokens.push(Token {
            generation: grant.generation,
            ends: grant.expires,
            given: at,
        });
    }

    /// When it was last given one of that generation. Those are one to the
    /// server, however often an answer was lost.
    fn last_given(&self, generation: u32) -> u64 {
        let given = self.tokens.iter().filter(|t| t.generation == generation);
        given.map(|token| token.given).max().unwrap()
    }

    fn restart(&mut self, at: u64) {
        self.seen = Seen::new();
        self.began = at;
    }

    fn takes(&self, token: Token, at: u64) -> bool {
        let recall = self.seen.recall(&ID, at - self.began);
        let hour = hour(at);
        // As the server looks at the date by its clock first.
        token.ends * 1_000_000 > hour.now
            && !access_is_over(&self.row, token.generation, token.ends, &recall, hour)
    }
}

#[test]
fn a_page_that_asks_for_many_things_at_once_has_none_of_its_new_tokens_refused() {
    for ahead in [0, 3 * HOUR, 3 * DAY, 400 * DAY] {
        for restarted in [false, true] {
            let mut app = App::signed_in(ahead);
            if restarted {
                app.restart(HOUR);
            }
            let first = app.tokens.len();
            for n in 0..20 {
                app.refresh(app.row.generation, HOUR + n * 50);
            }
            let at = HOUR + 2 * SECOND;
            for token in &app.tokens[first..] {
                assert!(app.takes(*token, at), "{ahead} {}", token.generation);
            }
        }
    }
}

/// Whatever an app does, and however often the server starts: what it was
/// given in the last ten minutes, by a server that has been up since, is
/// taken. What was last given more than 25 minutes ago, and is from before the
/// one it brought last, is not, on any day and whatever date is on it.
#[test]
fn what_is_ten_minutes_old_is_taken_and_what_is_25_minutes_old_is_not() {
    let mut random = 1_u64;
    let mut pick = |from: &[u64]| {
        random = random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        from[usize::try_from(random >> 40).unwrap() % from.len()]
    };
    let gaps = [
        20,
        300,
        5 * SECOND,
        MINUTE,
        4 * MINUTE,
        10 * MINUTE,
        24 * MINUTE + 30 * SECOND,
        HOUR,
        11 * HOUR,
    ];
    let (mut young, mut old) = (0, 0);
    for _ in 0..400 {
        let mut app = App::signed_in(pick(&[0, 40 * MINUTE, 3 * HOUR, 2 * DAY, 400 * DAY]));
        let mut at = 0;
        for _ in 0..80 {
            at += pick(&gaps);
            match pick(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]) {
                0 => app.restart(at),
                // No answer comes for a while, and it goes on asking.
                2 if app.row.brought > 0 => {
                    for _ in 0..pick(&[3, 12, 40]) {
                        at += 50 * SECOND;
                        app.refresh(app.row.brought, at);
                    }
                }
                // The answer was lost, and it asks again with the same one.
                1 if app.row.brought > 0 => app.refresh(app.row.brought, at),
                _ => app.refresh(app.row.generation, at),
            }
            let at = at + pick(&[0, 200, 9 * MINUTE]);
            for token in app.tokens.iter().rev().take(90) {
                let age = at - token.given;
                if age < 10 * MINUTE && token.given >= app.began {
                    young += 1;
                    assert!(app.takes(*token, at), "{age} ms old and refused");
                } else if at - app.last_given(token.generation) >= 25 * MINUTE
                    && token.generation < app.row.brought
                {
                    old += 1;
                    assert!(!app.takes(*token, at), "{age} ms old and taken");
                }
            }
        }
    }
    assert!(young > 10_000 && old > 10_000, "{young} {old}");
}

/// One answer after another is lost for more than 25 minutes, as on a bad
/// line, and the app asks again within the minute each time. Then one comes,
/// and the page asks for several things at once.
#[test]
fn a_token_whose_answers_were_lost_for_an_hour_is_as_new_as_the_answer_that_came() {
    for ahead in [0, 3 * HOUR, 400 * DAY] {
        let mut app = App::signed_in(ahead);
        let mut at = 0;
        app.refresh(1, at);
        while at < HOUR {
            at += 50 * SECOND;
            app.refresh(1, at);
        }
        let token = app.tokens[app.tokens.len() - 1];
        for n in 1..4 {
            app.refresh(app.row.generation, at + n * 50);
        }
        assert!(app.takes(token, at + SECOND), "{ahead}");
    }
}
