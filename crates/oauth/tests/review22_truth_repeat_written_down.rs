//! Review of 58add5f. A rule that holds and that no test held.
//!
//! In the first minute after a server starts, a refresh token that comes
//! again is answered as before, and once a day that is written down, so that
//! the app counts as having come (`judge_refresh`, cb5ee43). Since e3860b5
//! what is written has to go on saying which token was last brought. With
//! `brought: 0` there every other test passes, and an app that asks twice at
//! once just after a start, as one with two pages open does, is taken for a
//! thief at the second and signed out.
//!
//! The first test is that. The second says that a repeat within a day of
//! the last refresh writes nothing, which nothing else asks for either. The
//! third is the control: once what was given has been used, the token from
//! before does end the session. In the first minute it is told to come later, as
//! one that others may have overtaken on its way.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{Look, Recall, RefreshBrought, Row, Verdict, judge_refresh};

const HOUR: u64 = 3_600_000_000;
const DAY: u64 = 24 * HOUR;
const BEGAN: u64 = 1_798_000_000_000_000;

/// The row of an app with a key that brought its first refresh token at
/// `BEGAN` and never heard the answer.
fn row() -> Row<'static> {
    Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation: 2,
        brought: 1,
        created: BEGAN - DAY,
        refreshed: BEGAN,
        expires: BEGAN + 700 * DAY,
        key_checked: Some(BEGAN),
    }
}

/// Brings the first refresh token again, a second after the server started.
fn again(row: &Row<'_>, seen: u32, now: u64) -> Verdict<'static> {
    again_after(1000, row, seen, now)
}

/// The same, so many milliseconds after the start.
fn again_after(up: u64, row: &Row<'_>, seen: u32, now: u64) -> Verdict<'static> {
    let brought = RefreshBrought {
        client_id: "client",
        jkt: "key",
        generation: 1,
        replayed_proof: false,
        look: Look::There,
    };
    let recall = Recall {
        seen,
        given_ago: up,
        brought_ago: up,
        young_from: u32::MAX,
    };
    judge_refresh(row, &brought, recall, true, now)
}

#[test]
fn two_pages_that_ask_at_once_just_after_a_start_are_both_answered() {
    let now = BEGAN + 2 * DAY;
    let mut row = row();
    let Verdict::Move(change, first) = again(&row, 0, now) else {
        panic!("the first is written down");
    };
    assert_eq!((change.generation, change.refreshed), (2, now));
    assert_eq!(change.key_checked, Some(now));
    row.generation = change.generation;
    row.brought = change.brought;
    row.refreshed = change.refreshed;
    row.key_checked = change.key_checked;
    match again(&row, 0, now) {
        Verdict::Again(second) => assert_eq!(second.generation, first.generation),
        other => panic!("the second was answered {other:?}"),
    }
}

#[test]
fn a_repeat_within_a_day_of_the_last_refresh_writes_nothing() {
    let answer = again(&row(), 0, BEGAN + 23 * HOUR);
    assert!(matches!(answer, Verdict::Again(_)), "{answer:?}");
}

#[test]
fn a_token_two_behind_ends_the_session_a_minute_after_the_server_started() {
    let mut row = row();
    row.generation = 3;
    row.brought = 2;
    let now = BEGAN + 2 * DAY;
    assert_eq!(again(&row, 3, now), Verdict::Overtaken);
    let answer = again_after(60_000, &row, 3, now);
    assert!(matches!(answer, Verdict::End(_)), "{answer:?}");
}
