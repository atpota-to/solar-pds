//! Review of cb3dde4. A limit that docs/oauth.md has under what is not done,
//! "A used code that seems new", and that it said too little of until this.
//!
//! A code that comes a second time within ten minutes ends its session. How
//! old it is, only the session can say where the clock is before the sign-in.
//! With the clock behind the last post too, the session gets older as its app
//! refreshes. With the clock past the last post it does not:
//! `Hour::for_session` holds it at its last refresh until the clock has come
//! to that hour. So an app that has been used all day has its code taken for
//! new, in the ten minutes after a start and after each refresh. The document
//! gave that only of a sign-in made while the clock was ahead. This one was
//! made while it was right.
//!
//! A board comes to be there when it starts at the hour that was last written
//! down, or at the day its system was built, and does not learn the time.
//! Whoever finds the code in a browser's history then signs that person out of
//! that app, and gets nothing by it. To add what has gone by would end a
//! session early that was dated ahead, which is why it is left so. If the first
//! test ever fails, the document can say less.
//!
//! These go by the rules alone. A server's own time cannot be moved from
//! here, so what `desk.rs` does with each request is written out.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    CodeBrought, Hour, Look, RefreshBrought, Row, Seen, Verdict, judge_code, judge_refresh,
    session_end,
};
use solarpds_oauth::tokens::SessionId;

/// Times are in minutes, but for those the rules are given.
const MINUTE: u64 = 60_000_000;
const HOUR: u64 = 60;
const DAY: u64 = 24 * HOUR;
/// When someone signed in, by a clock that was right.
const SIGNED_IN: u64 = 1_798_000_000_000_000 / MINUTE;

const ID: SessionId = SessionId::from_bytes([7; 16]);

/// What becomes of an app's session if a stranger brings its code five minutes
/// after its last refresh. The box was started again just after the sign-in,
/// with its clock so far back. The last post is a week older than the sign-in.
/// The app has refreshed every 24 minutes since, for twenty hours.
fn a_stranger_brings_the_code(back: u64) -> Verdict<'static> {
    let clock = SIGNED_IN - back;
    let posted = SIGNED_IN - 7 * DAY;
    // `Memory::hour`, so many minutes after the start.
    let hour = |up: u64| Hour {
        now: (clock + up).max(posted + up) * MINUTE,
        behind: clock + up < posted,
    };
    let mut seen = Seen::new();
    let mut row = Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation: 1,
        brought: 0,
        created: SIGNED_IN * MINUTE,
        refreshed: SIGNED_IN * MINUTE,
        expires: session_end(SIGNED_IN * MINUTE, false),
        key_checked: None,
    };
    let mut up = 0;
    while up < 20 * HOUR {
        up += 24;
        let recall = seen.recall(&ID, up * 60_000);
        let brought = RefreshBrought {
            client_id: "client",
            jkt: "key",
            generation: row.generation,
            replayed_proof: false,
            look: Look::Nothing,
        };
        let now = hour(up).for_session(row.refreshed, &recall);
        let Verdict::Move(change, _) = judge_refresh(&row, &brought, recall, true, now) else {
            panic!("not refreshed");
        };
        row.generation = change.generation;
        row.brought = change.brought;
        row.refreshed = change.refreshed;
        seen.gave(ID, change.generation, change.brought, up * 60_000);
    }
    up += 5;
    let recall = seen.recall(&ID, up * 60_000);
    let brought = CodeBrought {
        client_id: "client",
        jkt: "another key",
        redirect_uri: "https://app.example/callback",
        verifier: "",
        replayed_proof: false,
    };
    judge_code(&row, &brought, true, hour(up).for_code(&row, &recall))
}

fn refused(verdict: Verdict<'_>) -> bool {
    matches!(verdict, Verdict::Refuse(_))
}

#[test]
fn a_code_from_this_morning_is_taken_for_new_where_the_clock_is_past_the_last_post_only() {
    let verdict = a_stranger_brings_the_code(DAY);
    assert!(matches!(verdict, Verdict::End(_)), "{verdict:?}");
}

/// With the clock before the last post as well, the session does get older.
#[test]
fn it_is_not_where_the_clock_is_before_the_last_post() {
    let verdict = a_stranger_brings_the_code(30 * DAY);
    assert!(refused(verdict), "{verdict:?}");
}

#[test]
fn nor_is_it_where_the_clock_is_right() {
    let verdict = a_stranger_brings_the_code(0);
    assert!(refused(verdict), "{verdict:?}");
}
