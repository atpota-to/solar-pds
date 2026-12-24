//! Somebody has lived here since before there were spaces, so that the store has no key
//! for them, and nor does her identity. She goes to another server, a copy of the store
//! is made while she is away, and she comes home, which gives her that key. The copy is
//! put back. Her account is in it as she left it, deactivated, and her identity names
//! this server with the store's key for her repo and a key for spaces that is not in the
//! copy: she is active nowhere.
//!
//! `docs/power.md` says that the first run of the `move-in` that she came by prints the
//! command that finishes the move once more. What it prints is done here.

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
use rusqlite::Connection;
use solarpds_repo::plc;

/// Has the account be one that was made before there were spaces: no key for them is in
/// the store or in the identity.
fn from_before_spaces(scene: &Scene) {
    let db = Connection::open(scene.dir.file("here.db")).unwrap();
    db.execute("DELETE FROM account_key WHERE name = 'atproto_kem'", [])
        .unwrap();
    let log = scene.directory.log(&scene.did);
    let mut state = scene.directory.state(&scene.did);
    state
        .verification_methods
        .retain(|(name, _)| name != "atproto_kem");
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let rotation = scene.here().plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &rotation).unwrap();
    scene.directory.take(&scene.did, op);
    assert_eq!(scene.directory.key(&scene.did, "atproto_kem"), None);
}

/// She was away when the copy was made, has come home since, and the copy is put back.
fn away_and_home(name: &str) -> Scene {
    let scene = Scene::going(name);
    from_before_spaces(&scene);
    scene.leave(&[]).done();
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    scene.copy().done();
    scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    run("rm -f here.db here.db-* && cp copy/here.db .");
    run("solarpds wake here.db");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(false));
    assert_eq!(scene.directory.endpoint(&scene.did), "https://here.test");
    scene
}

#[test]
fn whoever_was_away_when_the_copy_was_made_is_told_how_to_be_active_again() {
    active_by_what_is_printed(&away_and_home("r35-key"));
}

/// The first run, and then the command that it prints.
#[track_caller]
fn active_by_what_is_printed(scene: &Scene) {
    let said = scene.copy().stopped(&["names this server"]);
    let begins = if said.contains("solarpds move-in") {
        "solarpds move-in"
    } else {
        "solarpds activate"
    };
    let line = printed(&said, begins);
    let ran = pasted(&scene.dir, &line);
    assert_eq!(
        active(&scene.here(), &scene.did),
        Some(true),
        "`{line}` is what was printed, and it says: {}\nand before that was said: {said}",
        ran.said
    );
}

/// The same of somebody who never lived here before: the copy was made between the two
/// runs of the move that she came by, and the key for spaces is made by the second.
#[test]
fn and_so_is_whoever_was_half_here_when_the_copy_was_made() {
    let scene = Scene::coming("r35-key-half");
    scene.copy().done();
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    scene.finish().done();
    run("rm -f here.db here.db-* && cp copy/here.db .");
    run("solarpds wake here.db");
    active_by_what_is_printed(&scene);
}

/// There is a way on, with any word for the code, and the key for spaces after it.
#[test]
fn any_word_for_the_code_has_her_active_again() {
    let scene = away_and_home("r35-key-any");
    let said = scene.run(scene.in_args(), &["--token", "x"]).done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{said}");
    pasted(&scene.dir, &printed(&said, "solarpds spaces on")).done();
}
