//! What an account left at another server when it came here without its spaces,
//! and what becomes of that when it goes back there with `move-out`.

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

use mover::*;
use review31_moving::Scene;

/// Comes here and leaves what it has in spaces where it is, writes one line here
/// in spaces of the same names, and goes back. Gives what the last run said.
fn there_and_back(scene: &Scene, more: &[&str]) -> Ran {
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR, &scene.stays], false);
    for uri in [&own, &far] {
        write(&there, &scene.did, uri, "letters", "years of them", &[]);
    }
    drop(there);
    let mut first = scene.in_args();
    first.extend(more);
    Ran::of(&solarpds(&scene.dir, &first).output().unwrap()).done();
    let mut second = first.clone();
    second.extend(["--token", "12345-ABCDE"]);
    Ran::of(&solarpds(&scene.dir, &second).output().unwrap()).done();
    // An app makes its one space here, and she writes one line in each.
    let here = scene.here();
    found(&here, &scene.did, &own, &[], false);
    for uri in [&own, &far] {
        write(&here, &scene.did, uri, "new", "one line", &[]);
    }
    drop(here);
    assert_eq!(
        notes(&scene.other.store(), &scene.did, &own),
        ["letters"],
        "what was left there"
    );
    scene.leave(&[])
}

#[test]
fn what_was_left_there_without_spaces_is_not_replaced_without_a_word() {
    let scene = Scene::coming("left-there");
    let ran = there_and_back(&scene, &["--without-spaces"]);
    let there = scene.other.store();
    let left = [scene.own(), scene.far()].map(|uri| notes(&there, &scene.did, &uri));
    let kept = left
        .iter()
        .all(|notes| notes.contains(&"letters".to_owned()));
    assert!(
        kept || ran.said.contains("letters") || ran.said.contains("replace"),
        "of the letters that were left there, {left:?} are there, and the members of the space \
         are {:?}. All that was said is:\n{}",
        members(&there, &scene.own()),
        ran.said
    );
}

#[test]
fn a_space_that_was_left_there_by_its_name_is_not_replaced_without_a_word() {
    let scene = Scene::coming("left-by-name");
    let (own, far) = (scene.own(), scene.far());
    let ran = there_and_back(&scene, &["--leave-space", &own, "--leave-space", &far]);
    let there = scene.other.store();
    let left = [own, far].map(|uri| notes(&there, &scene.did, &uri));
    let kept = left
        .iter()
        .all(|notes| notes.contains(&"letters".to_owned()));
    assert!(
        kept || ran.said.contains("replace"),
        "of the letters that were left there, {left:?} are there. All that was said is:\n{}",
        ran.said
    );
}
