//! Whoever came home and left a space where it was, and goes back there.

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

/// Somebody who left with a line in somebody else's space, wrote there for
/// years at the other server, and came home with these words.
fn wrote_away(name: &str, words: &[&str]) -> Scene {
    let scene = Scene::going(name);
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "first", "a line", &[]);
    scene.leave(&[]).done();
    write(
        &scene.other.store(),
        &scene.did,
        &far,
        "letters",
        "years of them",
        &[],
    );
    scene.run(scene.in_args(), words).done();
    scene
        .run(scene.in_args(), &[words, &TOKEN].concat())
        .done();
    scene
}

#[track_caller]
fn still_there(scene: &Scene) {
    let ran = scene.leave(&[]);
    let there = notes(&scene.other.store(), &scene.did, &scene.far());
    assert!(
        there.contains(&"letters".to_owned()),
        "what was left at the other server is gone there, and was nowhere else: {there:?}. All \
         that was said is:\n{}",
        ran.said
    );
}

#[test]
fn what_was_left_there_with_all_spaces_is_not_replaced_unasked_by_going_back() {
    let scene = wrote_away("all-left", &["--without-spaces"]);
    still_there(&scene);
}

#[test]
fn what_was_left_there_by_its_name_is_not_replaced_unasked_by_going_back() {
    let far = room(FAR, "far");
    let scene = wrote_away("one-left", &["--leave-space", &far]);
    still_there(&scene);
}
