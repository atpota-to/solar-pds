//! A space in which all was deleted at one of two servers, while the other still
//! has it: where only some of it was deleted, that is asked about.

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

#[test]
fn what_was_emptied_at_home_is_not_full_again_unasked() {
    let scene = Scene::going("emptied");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "secret", "x", &[]);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    wipe(&scene.here(), &scene.did, &far);
    scene.leave(&["--without-spaces"]).done();
    let ran = scene.copy();
    assert_eq!(
        notes(&scene.here(), &scene.did, &far),
        Vec::<String>::new(),
        "it was all deleted here, and is here again unasked. All that was said is:\n{}",
        ran.said
    );
}

#[test]
fn what_was_emptied_there_is_not_full_again_at_home_without_a_word() {
    let scene = Scene::going("emptied-there");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "secret", "x", &[]);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    write(&scene.here(), &scene.did, &far, "new", "x", &[]);
    scene.leave(&["--without-spaces"]).done();
    wipe(&scene.other.store(), &scene.did, &far);
    let ran = scene.copy();
    let here = notes(&scene.here(), &scene.did, &far);
    assert!(
        !here.contains(&"secret".to_owned()) || ran.said.contains(&far),
        "it was all deleted there, and is here again: {here:?}. All that was said is:\n{}",
        ran.said
    );
}
