//! Somebody was away when a copy of the store was made and has come home since, and the
//! copy was put back. She has deleted her account at the other server meanwhile, as one
//! does after a move. The space that she keeps was let go of here when she left, so it is
//! not in the copy; only what she had written in it is.
//!
//! What is printed ends in `solarpds activate`. Where the other server is silent, the run
//! says that the space itself is not here, that one made anew under its name has what is
//! here of it deleted, and how to keep that first. Here nothing says so, and her app makes
//! the space anew.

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

/// All that is said on the way, with the other server as it is by then.
fn told(name: &str, gone: fn() -> Reply) -> (Scene, String) {
    let scene = Scene::going(name);
    let run = |line: &str| pasted(&scene.dir, line).done();
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    scene.copy().done();
    scene.finish().done();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    scene.other.twist(move |_| Some(gone()));
    let mut said = scene.copy_by_did().said;
    said += &if said.contains("solarpds move-in") {
        pasted(&scene.dir, &printed(&said, "solarpds move-in")).said
    } else {
        scene.finish_by_did().said
    };
    if said.contains("solarpds activate") {
        said += &pasted(&scene.dir, &printed(&said, "solarpds activate")).said;
    }
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{said}");
    (scene, said)
}

/// Her app finds no such space, and makes it.
#[track_caller]
fn keeps_it((scene, said): (Scene, String)) {
    let (here, own) = (scene.here(), scene.own());
    assert_eq!(members(&here, &own), None);
    assert_eq!(notes(&here, &scene.did, &own), ["one"]);
    if said.contains("solarpds spaces export") {
        return;
    }
    found(&here, &scene.did, &own, &[&scene.stays], false);
    assert_eq!(
        notes(&here, &scene.did, &own),
        ["one"],
        "nothing said that the space is not here, or what becomes of what she wrote in it:\n{said}"
    );
}

#[test]
fn whose_account_there_is_deleted_is_told_that_the_space_is_not_here() {
    keeps_it(told("r38-deleted", || {
        let words = "Invalid identifier or password";
        Reply::error(401, "AuthenticationRequired", words)
    }));
}

/// The control.
#[test]
fn whose_server_there_is_gone_is_told_so() {
    keeps_it(told("r38-gone", || {
        Reply::error(502, "BadGateway", "Bad gateway")
    }));
}
