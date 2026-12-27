//! The code of a move in is good for one use and for a quarter of an hour. When it
//! is spent or too old, the command says how to get another, for the owner cannot
//! see from "Token is invalid" that the first command, without `--token`, asks for
//! one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod mover;
mod review31_moving;

use mover::*;
use review31_moving::Scene;

const SIGN: &str = "com.atproto.identity.signPlcOperation";

/// What the command ends with says to run it without `--token` for a new code.
#[track_caller]
fn says_how_to_get_a_new_code(ran: &Ran) {
    assert!(!ran.ok, "{}", ran.said);
    let last = ran.said.lines().last().unwrap_or_default();
    assert!(
        last.contains("without --token"),
        "all that is said of the code is:\n{last}"
    );
}

/// The old server's answer is lost on the way after it has signed, as a proxy in
/// front of it does when it has waited long enough. That spends the code, so the
/// same command again is refused, by the reference in these words.
#[test]
fn a_code_that_was_spent_on_a_lost_answer_is_said_to_be() {
    let scene = Scene::coming("spent");
    scene.copy().done();
    let mut asked = 0;
    scene.other.twist(move |req| {
        (req.nsid == SIGN).then(|| {
            asked += 1;
            match asked {
                1 => Reply::error(504, "UpstreamTimeout", "Gateway Timeout"),
                _ => Reply::error(400, "InvalidToken", "Token is invalid"),
            }
        })
    });
    assert!(!scene.finish().ok);
    says_how_to_get_a_new_code(&scene.finish());
}

/// The code lay in the mailbox for too long.
#[test]
fn a_code_that_is_too_old_is_said_to_be() {
    let scene = Scene::coming("old-code");
    scene.copy().done();
    scene.other.twist(|req| {
        (req.nsid == SIGN).then(|| Reply::error(400, "ExpiredToken", "Token is expired"))
    });
    says_how_to_get_a_new_code(&scene.finish());
}
