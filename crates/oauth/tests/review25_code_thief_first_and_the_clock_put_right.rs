//! Review of cb3dde4. A limit that docs/oauth.md has under what is not done,
//! "A used code that seems old", and did not until this.
//!
//! A code that comes a second time within ten minutes ends its session, as the
//! first may have been a thief's. How old it is goes by the clock where that
//! is later than anything written down. A board with no clock of its own
//! starts behind and learns the time a while later. If someone signs in just
//! before that, and a thief is first with the code, it is as old when the app
//! brings it as the clock was behind: days. So the app is only refused, and
//! the thief's session goes on. The person signs in again, and sees no more of
//! it than a second line for that app in the list of `/account/apps`.
//!
//! It takes a thief who has the app's verifier too, and an app that pushed its
//! request without a proof: with one, the code goes to that key only. The
//! server could go by its own time here, which nobody sets. That was thought
//! to be more than so rare a thing is worth. If the first test ever fails, the
//! document can say less.
//!
//! These go by the rules alone. A server's own time cannot be moved from
//! here, so what `desk.rs` does with each request is written out.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{CodeBrought, Hour, Row, Seen, Verdict, judge_code, session_end};
use solarpds_oauth::tokens::SessionId;

const MINUTE: u64 = 60_000_000;
const DAY: u64 = 24 * 60 * MINUTE;
const POSTED: u64 = 1_798_000_000_000_000;
const ID: SessionId = SessionId::from_bytes([7; 16]);

/// What becomes of the thief's session when the app brings its code, two
/// minutes after the thief did. The last post is two days old, and the server
/// was started a minute before the sign-in with its clock behind that. If
/// `learned`, it has been told the time since the thief came.
fn the_app_comes_second(learned: bool) -> Verdict<'static> {
    let created = POSTED + MINUTE;
    let code = |jkt| CodeBrought {
        client_id: "client",
        jkt,
        redirect_uri: "https://app.example/callback",
        verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
        replayed_proof: false,
    };
    let row = Row {
        client_id: "client",
        jkt: None,
        redirect_uri: Some("https://app.example/callback"),
        challenge: Some("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"),
        refreshes: true,
        generation: 0,
        brought: 0,
        created,
        refreshed: created,
        expires: session_end(created, false),
        key_checked: None,
    };
    let mut seen = Seen::new();
    // The thief, half a minute after the sign-in.
    let hour = Hour {
        now: created + MINUTE / 2,
        behind: true,
    };
    let now = hour.for_code(&row, &seen.recall(&ID, 90_000));
    let Verdict::Move(change, _) = judge_code(&row, &code("the thief's"), true, now) else {
        panic!("not exchanged");
    };
    let row = Row {
        jkt: Some("the thief's"),
        redirect_uri: None,
        challenge: None,
        generation: change.generation,
        brought: change.brought,
        refreshed: change.refreshed,
        expires: change.expires,
        ..row
    };
    seen.gave(ID, change.generation, change.brought, 90_000);
    // The app, two minutes later.
    let hour = if learned {
        Hour {
            now: POSTED + 2 * DAY,
            behind: false,
        }
    } else {
        Hour {
            now: created + MINUTE / 2 + 2 * MINUTE,
            behind: true,
        }
    };
    let now = hour.for_code(&row, &seen.recall(&ID, 210_000));
    judge_code(&row, &code("the app's"), true, now)
}

#[test]
fn an_app_that_comes_second_is_only_refused_where_the_clock_was_put_right_between() {
    let verdict = the_app_comes_second(true);
    assert!(matches!(verdict, Verdict::Refuse(_)), "{verdict:?}");
}

/// Where the clock was left alone, it ends the thief's session.
#[test]
fn an_app_that_comes_second_ends_the_thiefs_session() {
    let verdict = the_app_comes_second(false);
    assert!(matches!(verdict, Verdict::End(_)), "{verdict:?}");
}
