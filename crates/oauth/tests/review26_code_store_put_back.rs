//! Review of b963b42. After a store was put back from a copy, every access
//! token that an app was given since the copy was made is good again, for 25
//! minutes after each start until the app refreshes, if its session is dated
//! ahead of the clock. docs/oauth.md said it of the last one and the one
//! before it, and says it of these as well now.
//!
//! A row put back is at the generation it had when it was copied. Whatever was
//! given after that is of a higher one than the row's, and `access_is_over`
//! takes all of those for the one that was given last. That the newest of them
//! is taken is meant: `a_store_put_back_from_a_copy_catches_up_with_its_clients`
//! in `crates/server/tests/oauth_desk.rs` holds it. The server cannot tell it
//! from the others.
//!
//! On the whole server, with an app signed in to while the clock was twenty
//! days ahead and one refresh an hour for a day, 25 of 25 tokens were taken
//! after the copy was put back, and 2 of 25 after a start without that. It was
//! so at cb3dde4 as well. It is of use only to someone who has such a token
//! and the app's key.
//!
//! These go by the rules alone.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::session::{
    Hour, Look, RefreshBrought, Row, Seen, Verdict, access_is_over, judge_refresh, session_end,
};
use solarpds_oauth::tokens::SessionId;

const SECOND: u64 = 1_000_000;
const DAY: u64 = 86_400 * SECOND;
const NOW: u64 = 1_798_000_000 * SECOND;
const ID: SessionId = SessionId::from_bytes([7; 16]);
/// What the row was last refreshed at: twenty days from now.
const DATED: u64 = NOW + 20 * DAY;
/// Until when every token of the session says it is good, in seconds.
const ENDS: u64 = DATED / SECOND + 25 * 60;
/// How long ago the server was started, in milliseconds.
const UP: u64 = 5 * 60_000;
const HOUR: Hour = Hour {
    now: NOW,
    behind: false,
};

/// The session's row at `generation`.
fn row(generation: u32) -> Row<'static> {
    Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation,
        brought: generation - 1,
        created: DATED,
        refreshed: DATED,
        expires: session_end(DATED, false),
        key_checked: None,
    }
}

/// Which of the tokens an app was given in a day, 1 to 26, are taken five
/// minutes after a start, with the row at `generation`.
fn taken(generation: u32) -> Vec<u32> {
    let recall = Seen::new().recall(&ID, UP);
    (1..=26)
        .filter(|token| !access_is_over(&row(generation), *token, ENDS, &recall, HOUR))
        .collect()
}

#[test]
fn all_that_were_given_since_the_copy_are_taken_after_the_store_was_put_back() {
    // The copy was made when the row was at 3.
    assert_eq!(taken(3), (2..=26).collect::<Vec<_>>());
}

/// The control: the same start with the store as it was.
#[test]
fn control_with_the_store_as_it_was_only_the_last_two_are() {
    assert_eq!(taken(26), [25, 26]);
}

/// The other control: the app goes on with the refresh token it has, whatever
/// becomes of its access token, and then none of the old ones is taken.
#[test]
fn control_once_the_app_has_refreshed_none_of_them_is() {
    let mut seen = Seen::new();
    let brought = RefreshBrought {
        client_id: "client",
        jkt: "key",
        generation: 26,
        replayed_proof: false,
        look: Look::Nothing,
    };
    let there = row(3);
    let recall = seen.recall(&ID, UP);
    let now = HOUR.for_session(there.refreshed, &recall);
    let Verdict::Move(change, grant) = judge_refresh(&there, &brought, recall, true, now) else {
        panic!("not refreshed");
    };
    assert_eq!((change.generation, change.brought), (27, 26));
    seen.gave(ID, 27, 26, UP);
    let recall = seen.recall(&ID, UP + 1000);
    let over = |token, ends| access_is_over(&row(27), token, ends, &recall, HOUR);
    assert!(!over(27, grant.expires));
    assert!((1..26).all(|token| over(token, ENDS)));
}
