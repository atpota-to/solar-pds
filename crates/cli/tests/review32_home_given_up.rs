//! A move here that was begun and given up, and another one later from a third
//! server that never had any of the account's spaces.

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

/// Somebody at the old server with a space of their own and a repo in
/// somebody else's, who began to move here, and went on to a third server with a
/// tool that knows nothing of spaces instead.
fn given_up(name: &str) -> (Scene, Pds) {
    let scene = Scene::coming(name);
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "letters", "years of them", &[]);
    write(&there, &scene.did, &far, "letters", "years of them", &[]);
    drop(there);
    scene.copy().done();
    let third = third(&scene, "third");
    moved_by_another_tool(&scene, &scene.other, &third);
    (scene, third)
}

#[test]
fn what_a_move_that_was_given_up_brought_is_not_taken_for_deleted_at_another_server() {
    let (scene, third) = given_up("given-up");
    let ran = scene.run(in_from(&scene, &third), &[]);
    let here = scene.here();
    assert_eq!(
        (
            notes(&here, &scene.did, &scene.own()),
            notes(&here, &scene.did, &scene.far()),
            members(&here, &scene.own()),
        ),
        (
            vec!["letters".to_owned()],
            vec!["letters".to_owned()],
            Some(vec![FAR.to_owned()])
        ),
        "nobody deleted any of it, and nobody was asked. All that was said is:\n{}",
        ran.said
    );
}

#[test]
fn what_a_move_that_was_given_up_brought_is_not_replaced_from_another_server_unasked() {
    let (scene, third) = given_up("given-up-anew");
    let far = scene.far();
    write(&third.store(), &scene.did, &far, "new", "one line", &[]);
    let ran = scene.run(in_from(&scene, &third), &["--leave-space", &scene.own()]);
    let here = notes(&scene.here(), &scene.did, &far);
    assert!(
        here.contains(&"letters".to_owned()),
        "what was here in {far} is gone, and was never at the third server: {here:?}. All that was \
         said is:\n{}",
        ran.said
    );
}
