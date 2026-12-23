//! Review of b963b42. A session that `Seen` has had to forget, because 1,024
//! others came since its last request, has an access token refused that it was
//! given ten seconds ago, if it has refreshed twice since.
//!
//! The comment on `Seen` had it that a session cannot be signed out for being
//! forgotten. That was so until 67b8720. What is known to be new is remembered
//! there as well since, and where nothing is known a token from before the last
//! two is refused. An app that has a token refused on its second try throws
//! its session away.
//!
//! It is left like that, and the comment says it. The token has to be on its
//! way while 1,024 other sessions make a request, so someone with an account
//! here would have to do it with sessions of their own. To take such a token
//! would bring back what 67b8720 mended.
//!
//! These go by the rules alone.

#![allow(clippy::unwrap_used)]

use solarpds_oauth::session::{Hour, Row, Seen, access_is_over, session_end};
use solarpds_oauth::tokens::SessionId;

const SECOND: u64 = 1_000_000;
const NOW: u64 = 1_798_000_000 * SECOND;
/// How long the server has been up, in milliseconds.
const UP: u64 = 3_600_000;

fn id(n: u32) -> SessionId {
    let mut id = [0; 16];
    id[..4].copy_from_slice(&n.to_be_bytes());
    SessionId::from_bytes(id)
}

/// Whether an app's token is taken ten seconds after it was given. It has
/// refreshed twice since, and so many other sessions have made a request.
fn is_taken_after(others: u32) -> bool {
    let mut seen = Seen::new();
    for (generation, at) in [(1, 0), (2, UP), (3, UP + 300), (4, UP + 600)] {
        seen.gave(id(0), generation, generation - 1, at);
    }
    for n in 1..=others {
        seen.note(id(n), 1);
    }
    let row = Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation: 4,
        brought: 3,
        created: NOW - 3600 * SECOND,
        refreshed: NOW,
        expires: session_end(NOW, false),
        key_checked: None,
    };
    let hour = Hour {
        now: NOW + 10 * SECOND,
        behind: false,
    };
    let ends = NOW / SECOND + 25 * 60;
    let recall = seen.recall(&id(0), UP + 10_000);
    !access_is_over(&row, 2, ends, &recall, hour)
}

#[test]
fn an_app_that_is_forgotten_has_a_token_from_before_two_refreshes_refused() {
    assert!(!is_taken_after(1024));
}

/// The control: one fewer, and the app is still remembered.
#[test]
fn control_an_app_that_is_remembered_has_not() {
    assert!(is_taken_after(1023));
}
