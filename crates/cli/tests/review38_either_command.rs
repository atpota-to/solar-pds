//! The directory took the operation of somebody's second run and gave no answer. She runs it
//! again, mistypes the password, and begins again at the first run with the right one.
//!
//! The server that she comes from has never been told that she has gone, and is told by
//! that.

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
mod review32_leave;

use mover::*;
use review31_moving::Scene;
use review32_leave::{directory_does, straight, whereabouts};

#[test]
fn a_run_with_the_right_password_finishes_what_one_with_a_wrong_one_did_not() {
    let scene = Scene::coming("r38-either");
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(match directory.log(&did).len() {
            1 => reply,
            _ => Reply::error(504, "UpstreamTimeout", "Gateway Timeout"),
        })
    });
    scene.finish().stopped(&["may have taken"]);
    straight(&scene);
    scene.other.twist(|_| {
        let words = "Invalid identifier or password";
        Some(Reply::error(401, "AuthenticationRequired", words))
    });
    // Nobody has said by that whose account it is.
    let second = scene.finish().stopped(&["Invalid identifier"]);
    assert!(!whereabouts(&scene).here, "{second}");
    scene.other.straight();
    // Either run does what is left to do by then.
    let first = scene.copy().done();
    let so = whereabouts(&scene);
    assert!(
        so.here && !so.named_there && !so.there,
        "{so:?}:\n{second}\n{first}"
    );
}
