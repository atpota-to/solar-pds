//! Commands and sentences that a move prints, each held against what is so when
//! it is printed: a command is run as it stands.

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
use review32_leave::{pasted, printed};

/// While the server is asleep a move does not begin, and says to run a command
/// first. That command lacks the store, and run as it stands it does nothing.
#[test]
fn the_command_that_opens_writes_can_be_run_as_it_is_printed() {
    let scene = Scene::going("r33-words-wake");
    let wind_down = solarpds(&scene.dir, &["wind-down", "here.db"]).output();
    Ran::of(&wind_down.unwrap()).done();
    let stopped = scene.leave(&[]);
    assert!(!stopped.ok, "it went: {}", stopped.said);
    let line = printed(&stopped.said, "solarpds wake");
    let woken = pasted(&scene.dir, &line);
    assert!(
        woken.ok,
        "`{line}` was printed, and says when it is run: {}",
        woken.said
    );
}

/// The last step of coming home did not go through, so the account is active at
/// both servers. The next move-out says that it is deactivated at the other one.
#[test]
fn an_account_that_is_active_there_is_not_said_to_be_deactivated() {
    let scene = Scene::going("r33-words-both");
    scene.leave(&[]).done();
    scene.copy().done();
    let last = "com.atproto.server.deactivateAccount";
    scene
        .other
        .twist(move |req| (req.nsid == last).then(|| Reply::error(503, "Busy", "Later")));
    let home = scene.finish();
    assert!(!home.ok, "nothing was left to do: {}", home.said);
    scene.other.straight();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));

    let ran = scene.leave(&[]);
    assert!(
        !ran.said.contains("already, deactivated"),
        "it was active there when this was said: {}",
        ran.said
    );
}
