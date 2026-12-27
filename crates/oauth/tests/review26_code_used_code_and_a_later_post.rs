//! Review of b963b42. Whose word there is for how old a used code is.
//!
//! docs/oauth.md said of a used code that seems new: "With the clock before
//! the sign-in only the session says how old the code is." It is so only if
//! nothing was posted since the sign-in. A post from after it says so too,
//! and then a code from days ago is refused and ends nothing, however little
//! the app was used and however often the server starts. The document says
//! that now.

#![allow(clippy::unwrap_used)]

use solarpds_oauth::session::{CodeBrought, Hour, Row, Seen, Verdict, judge_code, session_end};
use solarpds_oauth::tokens::SessionId;

const MINUTE: u64 = 60_000_000;
const DAY: u64 = 24 * 60 * MINUTE;
const SIGNED_IN: u64 = 1_798_000_000 * 1_000_000;

/// What becomes of the session of an app that was not used since it was signed
/// in to, if someone brings its code five minutes after the server started in
/// 1970. The last post was at `posted`.
fn a_stranger_brings_the_code(posted: u64) -> Verdict<'static> {
    let row = Row {
        client_id: "client",
        jkt: Some("key"),
        redirect_uri: None,
        challenge: None,
        refreshes: true,
        generation: 1,
        brought: 0,
        created: SIGNED_IN,
        refreshed: SIGNED_IN,
        expires: session_end(SIGNED_IN, false),
        key_checked: None,
    };
    let brought = CodeBrought {
        client_id: "client",
        jkt: "another key",
        redirect_uri: "https://app.example/callback",
        verifier: "",
        replayed_proof: false,
    };
    // `Memory::hour`, five minutes after the start.
    let hour = Hour {
        now: posted + 5 * MINUTE,
        behind: true,
    };
    let recall = Seen::new().recall(&SessionId::from_bytes([7; 16]), 5 * 60_000);
    judge_code(&row, &brought, true, hour.for_code(&row, &recall))
}

#[test]
fn a_code_from_before_the_last_post_is_old_though_the_clock_says_1970() {
    let verdict = a_stranger_brings_the_code(SIGNED_IN + DAY);
    assert!(matches!(verdict, Verdict::Refuse(_)), "{verdict:?}");
}

/// The control, which is the limit that the document means.
#[test]
fn control_one_from_after_the_last_post_is_taken_for_new_there() {
    let verdict = a_stranger_brings_the_code(SIGNED_IN - DAY);
    assert!(matches!(verdict, Verdict::End(_)), "{verdict:?}");
}
