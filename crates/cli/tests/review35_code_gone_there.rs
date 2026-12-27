//! Somebody was away when a copy of the store was made, came home after that, and deleted
//! the account at the server that she came from: it is of no more use to her. The copy is
//! put back. Her identity names this server, and she is deactivated here, as in the copy.
//!
//! `docs/power.md` sends her to the first run of the `move-in` that she came by, which
//! "prints the command that finishes its move once more". It signs in at the other server
//! before it looks at anything else.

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

/// Home again after the copy was made, with no account there any more, and the copy put
/// back.
fn gone_there(name: &str) -> Scene {
    let scene = Scene::going(name);
    scene.leave(&[]).done();
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    scene.copy().done();
    scene.finish().done();
    run("rm -f here.db here.db-* && cp copy/here.db .");
    run("solarpds wake here.db");
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.server.createSession").then(|| {
            let words = "Invalid identifier or password";
            Reply::error(401, "AuthenticationRequired", words)
        })
    });
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert_eq!(scene.directory.endpoint(&scene.did), "https://here.test");
    scene
}

/// The run that the document sends her to names a command, or says something that she can
/// go by.
#[test]
fn the_first_run_names_a_way_on() {
    let scene = gone_there("r35-gone");
    let said = scene
        .copy_by_did()
        .stopped(&["Invalid identifier or password"]);
    assert!(
        said.contains("solarpds "),
        "{} is active nowhere, and this is all that is said:\n{said}",
        scene.did
    );
}

/// There is a way on: the last run, with any word for the code, and what it prints.
#[test]
fn the_last_run_names_one() {
    let scene = gone_there("r35-gone-last");
    let said = scene
        .run(scene.did_args(), &["--token", "x"])
        .stopped(&["If it has no account there any more"]);
    pasted(&scene.dir, &printed(&said, "solarpds activate")).done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
}
