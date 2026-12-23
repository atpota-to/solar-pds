//! A list of spaces that leaves one of the account's own out, once that space
//! has been copied here. The docs say that nothing is deleted here before the
//! old server has said so when asked for the space by name.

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
mod review32_home;

use mover::*;
use review31_moving::Scene;
use review32_home::*;
use serde_json::json;

/// Somebody with one space of their own at the old server, with two people in
/// it, in which they have written nothing themselves. It has been copied here
/// once, and then the old server's list leaves it out.
fn left_out(name: &str, published: bool) -> (Scene, String) {
    let scene = Scene::coming(name);
    let own = scene.own();
    let who = [FAR, &scene.stays];
    found(&scene.other.store(), &scene.did, &own, &who, published);
    scene.copy().done();
    assert_eq!(members(&scene.here(), &own).map(|all| all.len()), Some(2));
    scene
        .other
        .twist(|req| (req.nsid == LIST).then(|| Reply::json(&json!({"spaces": []}))));
    (scene, own)
}

#[test]
fn a_published_space_that_a_list_leaves_out_is_asked_for_before_it_is_deleted_here() {
    let (scene, own) = left_out("published", true);
    scene
        .other
        .asked("com.atproto.space.getLatestCommit");
    let ran = scene.copy();
    let asked = scene.other.asked("com.atproto.space.getLatestCommit");
    assert_eq!(
        members(&scene.here(), &own).map(|all| all.len()),
        Some(2),
        "the space and who is in it are deleted here, the old server has it with its members and \
         a repo in it, and was asked for that {asked} times. All that was said is:\n{}",
        ran.said
    );
}

#[test]
fn a_space_with_no_repo_that_a_list_leaves_out_is_asked_for_before_it_is_deleted_here() {
    let (scene, own) = left_out("unpublished", false);
    let ran = scene.copy();
    let asked = scene.other.asked("com.atproto.space.exportSpaceMeta");
    assert_eq!(
        members(&scene.here(), &own).map(|all| all.len()),
        Some(2),
        "the space and who is in it are deleted here, and the old server has it with its members \
         (asked for them {asked} times, the first run's one included). All that was said is:\n{}",
        ran.said
    );
}
