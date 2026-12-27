//! Review of 58add5f. What is said here was so there, and is mended since.
//!
//! It is about the rule that it is never earlier for a session than
//! its last refresh.
//!
//! The rule is for a board that starts with its clock behind. It holds as
//! well where the clock is right and it is the session's row that is wrong,
//! since the clock was once ahead, by up to thirty days. Then the hour stands
//! still for that session until the right clock has caught up with its row.
//!
//! An access token the app is given in that time, by a server whose clock is
//! right, is dated by the row and judged by the row. So it is good for as long
//! as the clock was once ahead, where docs/oauth.md says that an access token
//! is good for 25 minutes. So is every one after it. Whoever has a copy of one
//! and of the app's key has weeks in which they need not refresh, and
//! refreshing is what they would be noticed by. That a token given while the
//! clock was ahead can live too long is known. These are given after it.
//!
//! At 2af7278 there was no such rule, and the token was over after 25 minutes.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    Hour, Look, Recall, RefreshBrought, Row, Verdict, access_is_over, judge_refresh, session_end,
};

const SECOND: u64 = 1_000_000;
const MINUTE: u64 = 60 * SECOND;
const DAY: u64 = 24 * 60 * MINUTE;
/// The time it is when the clock has been put right.
const NOW: u64 = 1_798_000_000 * SECOND;

/// An app was signed in to while the clock was so far ahead, and refreshes
/// now that it is right. For how many minutes the server takes the access
/// token it is given.
fn minutes_good_for(ahead: u64) -> u64 {
    let signed_in = NOW + ahead - 30 * MINUTE;
    let row = Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation: 1,
        brought: 0,
        created: signed_in,
        refreshed: signed_in,
        expires: session_end(signed_in, false),
        key_checked: None,
    };
    let brought = RefreshBrought {
        client_id: "client",
        jkt: "key",
        generation: 1,
        replayed_proof: false,
        look: Look::Nothing,
    };
    let recall = Recall {
        seen: 1,
        given_ago: 30 * 60_000,
        brought_ago: 30 * 60_000,
        young_from: u32::MAX,
    };
    let Verdict::Move(change, grant) = judge_refresh(&row, &brought, recall, true, NOW) else {
        panic!("not refreshed");
    };
    let ends = grant.issued + grant.expires_in();
    let row = Row {
        generation: change.generation,
        brought: change.brought,
        refreshed: change.refreshed,
        ..row
    };
    (0..)
        .find(|minutes| {
            let hour = Hour {
                now: NOW + minutes * MINUTE,
                behind: false,
            };
            let recall = Recall {
                seen: 2,
                given_ago: minutes * 60_000,
                brought_ago: minutes * 60_000,
                young_from: u32::MAX,
            };
            access_is_over(&row, grant.generation, ends, &recall, hour)
        })
        .unwrap()
}

#[test]
fn a_token_given_once_the_clock_is_right_is_good_for_25_minutes_and_not_for_weeks() {
    assert_eq!(minutes_good_for(20 * DAY), 25);
}

/// The control: so it is where the clock was right all along, and where it
/// was too far ahead for the rule.
#[test]
fn a_token_is_good_for_25_minutes_where_the_rule_does_not_come_in() {
    assert_eq!(minutes_good_for(0), 25);
    assert_eq!(minutes_good_for(60 * DAY), 25);
}
