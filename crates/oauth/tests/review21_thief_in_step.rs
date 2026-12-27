//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! A thief with a copy of an app's refresh token and its key who comes
//! before the app each time, and leaves what he gets alone until the app has
//! come too, is never noticed.
//!
//! This is known: docs/oauth.md has it under what is not done, and
//! refreshing.rs has a test that says so. The reason given is that "to the
//! server the client's own refresh looks like one whose first answer was
//! lost". It does, because the row says how far the session has got and not
//! which token was last brought. When the app brings the token the thief
//! brought, it is given the very tokens he was given, so that both hold the
//! same ones once more. If the row said which generation was last brought,
//! the app could be given the generation after, and the one the thief has
//! would be known for used when he next comes. An app whose answer was
//! lost never comes with the tokens it never got, so it would lose nothing.
//!
//! The first test asks that he be noticed within a day. The second is the
//! same thief without the patience, who is noticed at the app's next refresh.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    Look, RefreshBrought, Row, Seen, Verdict, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;

const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;
const BEGAN: u64 = 1_798_000_000_000_000;
const ID: SessionId = SessionId::from_bytes([7; 16]);

/// The one session of a server, and how far it has got.
struct Session {
    generation: u32,
    brought: u32,
    seen: Seen,
}

impl Session {
    /// Brings the refresh token of a generation, and returns the generation
    /// that is given out for it, or `None` if that ended the session.
    fn refresh(&mut self, generation: u32, now_ms: u64) -> Option<u32> {
        let row = Row {
            client_id: "client",
            jkt: Some("key"),
            redirect_uri: None,
            challenge: None,
            refreshes: true,
            generation: self.generation,
            brought: self.brought,
            created: BEGAN,
            refreshed: BEGAN,
            expires: session_end(BEGAN, false),
            key_checked: None,
        };
        let brought = RefreshBrought {
            client_id: "client",
            jkt: "key",
            generation,
            replayed_proof: false,
            look: Look::Nothing,
        };
        let recall = self.seen.recall(&ID, now_ms);
        let now = BEGAN + now_ms * 1000;
        let given = match judge_refresh(&row, &brought, recall, true, now) {
            Verdict::Move(change, _) => {
                self.brought = change.brought;
                change.generation
            }
            Verdict::Again(grant) => grant.generation,
            Verdict::End(_) => return None,
            other => panic!("{other:?}"),
        };
        self.generation = given;
        self.seen.gave(ID, self.generation, self.brought, now_ms);
        Some(given)
    }
}

/// The app refreshes every twenty-five minutes and uses what it gets at
/// once. The thief has a copy of the first tokens and refreshes twelve
/// minutes before it. Returns after how many minutes the session was ended,
/// if that was within a day.
fn noticed_after(patient: bool) -> Option<u64> {
    let mut session = Session {
        generation: 1,
        brought: 0,
        seen: Seen::new(),
    };
    session.seen.gave(ID, 1, 0, 0);
    session.seen.note(ID, 1);
    let (mut app, mut thief) = (1, 1);
    let mut now = 0;
    while now < DAY {
        now += 13 * MINUTE;
        let Some(given) = session.refresh(thief, now) else {
            return Some(now / MINUTE);
        };
        thief = given;
        if !patient {
            session.seen.note(ID, thief);
        }
        now += 12 * MINUTE;
        let Some(given) = session.refresh(app, now) else {
            return Some(now / MINUTE);
        };
        app = given;
        session.seen.note(ID, app);
    }
    None
}

#[test]
fn a_thief_who_waits_for_the_app_each_time_is_noticed_within_a_day() {
    let after = noticed_after(true);
    assert!(after.is_some(), "he was not noticed in a day");
}

#[test]
fn a_thief_who_uses_what_he_gets_is_noticed_when_the_app_next_comes() {
    assert_eq!(noticed_after(false), Some(25));
}
