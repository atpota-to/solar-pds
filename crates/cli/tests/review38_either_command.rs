//! The directory took the operation of somebody's second run and gave no answer. She runs it
//! again, mistypes the password, and begins again at the first run with the right one. That
//! prints two commands: the one that finishes the move, and `solarpds activate`, which
//! "makes it active here as well". The shorter one is run.
//!
//! The server that she comes from has never been told that she has gone.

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
use review32_leave::{directory_does, pasted, printed, straight, whereabouts};

#[test]
fn either_command_that_is_printed_leaves_her_active_in_one_place_or_says_so() {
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
    let second = scene.finish().stopped(&["Invalid identifier"]);
    scene.other.straight();
    let first = scene.copy().stopped(&["names this server"]);
    // Whoever is told to choose by whether a move was under way knows which it is.
    if !first.contains("solarpds activate") || first.contains("if a move here was under way") {
        return;
    }
    let activate = first.lines().find(|it| it.contains("solarpds activate"));
    let activate = activate.unwrap();
    let last = pasted(&scene.dir, &printed(&first, "solarpds activate")).done();
    let so = whereabouts(&scene);
    assert!(so.here && !so.named_there);
    assert!(
        !so.there || activate.contains("deactivate") || last.contains(&scene.other.url),
        "she is active here and at {}. The second run with a wrong password said this:\n{second}\n\
         and the first run with the right one this:\n{first}\nof which she ran the last, and it \
         said this:\n{last}",
        scene.other.url
    );
}
