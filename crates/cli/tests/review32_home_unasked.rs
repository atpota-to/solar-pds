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
    scene.other.asked("com.atproto.space.getLatestCommit");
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

/// The space is taken for one that its owner deleted here, so that a later move
/// back deletes it at the server that had it all the while.
#[test]
fn a_space_that_a_list_left_out_is_not_deleted_there_too_by_going_back() {
    let (scene, own) = left_out("both-gone", false);
    // The list leaves it out in the last run too.
    let first = scene.copy();
    let second = scene.finish();
    scene.other.straight();
    assert_eq!(
        members(&scene.other.store(), &own).map(|all| all.len()),
        Some(2)
    );
    let back = scene.leave(&[]);
    assert_eq!(
        members(&scene.other.store(), &own).map(|all| all.len()),
        Some(2),
        "nobody deleted {own}, and it is at neither server now. All that was said is:\n{}\n{}\n{}",
        first.said,
        second.said,
        back.said
    );
}

/// A list that leaves the space out, from a server that is too ill to say
/// whether it has it.
#[test]
fn a_space_of_which_an_ill_server_says_nothing_is_kept_here_and_named() {
    let (scene, own) = left_out("ill", false);
    scene.other.twist(|req| match req.nsid.as_str() {
        LIST => Some(Reply::json(&json!({"spaces": []}))),
        "com.atproto.space.exportSpaceMeta" => {
            Some(Reply::error(500, "InternalServerError", "not today"))
        }
        _ => None,
    });
    scene.other.asked(CODE);
    scene
        .copy()
        .stopped(&[&format!("{own} was not copied: "), "not today"]);
    assert_eq!(scene.other.asked(CODE), 0);
    scene.finish().stopped(&[&own, "not today"]);
    assert_eq!(members(&scene.here(), &own).map(|all| all.len()), Some(2));
}
