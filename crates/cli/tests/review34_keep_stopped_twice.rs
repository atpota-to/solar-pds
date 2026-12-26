//! A move away to a server that has never had the account stops at the same place once
//! or twice: the policy and the members of a space are there, and the repo is not
//! taken. Somebody was let in here in between. The run after that asks nothing, however
//! often it stopped: what is there is what the last of them was about to send.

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

/// Who is let in here after the first run.
const NEW: &str = "did:plc:newnewnewnewnewnewnewnew";

/// Runs `move-out` against a server that takes no repo in a space.
fn stopped(scene: &Scene) -> String {
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.importRepo")
            .then(|| Reply::error(504, "UpstreamTimeout", "Gateway Timeout"))
    });
    let said = scene.leave(&[]).stopped(&["could not be brought to"]);
    scene.other.straight();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    said
}

/// Stops as often as `times`, and after the first time somebody is let in here. Then the
/// move goes through.
fn stops(name: &str, times: usize) {
    let scene = Scene::going(name);
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "letters", "years", &[]);
    stopped(&scene);
    enrol(&scene.here(), &own, &[NEW]);
    for _ in 1..times {
        stopped(&scene);
    }
    scene.leave(&[]).done();
    let there = scene.other.store();
    assert_eq!(notes(&there, &scene.did, &own), ["letters"]);
    assert!(members(&there, &own).unwrap().contains(&NEW.to_owned()));
}

#[test]
fn a_move_out_that_stopped_once_asks_nothing() {
    stops("stopped-once", 1);
}

#[test]
fn a_move_out_that_stopped_more_often_asks_nothing_either() {
    stops("stopped-twice", 2);
    stops("stopped-four-times", 4);
}
