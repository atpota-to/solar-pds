//! Somebody was away when a copy of the store was made and has come home since, and the
//! copy was put back: she is active nowhere. She signs in at the server that she came from
//! by an e-mail address, and that server is gone. `docs/power.md` sends her to the first
//! run of the `move-in` that she came by.
//!
//! If hers is the only move here that is not finished, she is told which DID to give. If
//! there is one more, of somebody whose operation the directory took without saying so,
//! neither run says that there is anything to do.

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
use review32_leave::{directory_does, pasted, straight};

/// Somebody from a third server, whose second run heard nothing from the directory.
fn another_unfinished(scene: &Scene) -> String {
    let third = Pds::start(&scene.dir, "third", &scene.directory);
    let at = &scene.directory;
    let did = make_account(&scene.dir, "third.db", "third.test", "third.test", at);
    let mut args = scene.in_args();
    args[3] = &third.url;
    args[5] = "third.test";
    scene.run(args.clone(), &[]).done();
    let (directory, who) = (scene.directory.clone(), did.clone());
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(match directory.log(&who).len() {
            1 => reply,
            _ => Reply::error(504, "UpstreamTimeout", "Gateway Timeout"),
        })
    });
    scene
        .run(args, &["--token", "12345-ABCDE"])
        .stopped(&["may have taken"]);
    straight(scene);
    assert_eq!(scene.directory.endpoint(&did), "https://here.test");
    assert_eq!(active(&scene.here(), &did), Some(false));
    did
}

/// What she is told, alone or with one more whose move is not finished.
fn told(name: &str, both: bool) {
    let scene = Scene::going(name);
    let line = |line: &str| pasted(&scene.dir, line).done();
    scene.leave(&[]).done();
    line("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    scene.copy().done();
    scene.finish().done();
    line("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    if both {
        another_unfinished(&scene);
    }
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    let mut args = scene.in_args();
    args[5] = "mover@example.com";
    let first = scene.run(args.clone(), &[]).stopped(&["502"]);
    let last = scene.run(args, &["--token", "x"]).stopped(&["502"]);
    assert!(
        first.contains(&scene.did) || last.contains(&scene.did),
        "{} is active nowhere. The first run says this:\n{first}\nand the second this:\n{last}",
        scene.did
    );
}

#[test]
fn whoever_gives_an_address_is_told_which_did_to_give() {
    told("r37-one", false);
}

#[test]
fn also_where_there_are_two_whose_moves_are_to_be_finished() {
    told("r37-both", true);
}
