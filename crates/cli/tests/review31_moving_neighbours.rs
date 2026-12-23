//! Someone who has an account here writes in the space of someone who is only
//! half here, or has left without their spaces. The space is kept somewhere
//! else, and its host there is to hear of the write.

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
use review31_moving::{Scene, owed_elsewhere, writer_at};

#[test]
fn a_write_in_the_space_of_someone_half_moved_in_is_owed_to_where_they_live() {
    let scene = Scene::coming("half");
    let own = scene.own();
    found(
        &scene.other.store(),
        &scene.did,
        &own,
        &[&scene.stays],
        true,
    );
    let owed = (scene.stays.clone(), own.clone());
    write(&scene.here(), &scene.stays, &own, "before", "hello", &[]);
    assert!(owed_elsewhere(&scene.here()).contains(&owed), "as it is");

    // The first run copies. The account still lives at the other server, and
    // may do so for good: nobody has to run the second.
    scene.copy().done();
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert!(
        owed_elsewhere(&scene.here()).contains(&owed),
        "what was owed before the copy is owed no more"
    );
    write(&scene.here(), &scene.stays, &own, "between", "hello", &[]);
    assert!(
        owed_elsewhere(&scene.here()).contains(&owed),
        "the host is never told: {:?}",
        scene.here().space_owed(10).unwrap()
    );
}

#[test]
fn a_write_in_the_space_of_someone_who_left_without_it_is_owed_to_where_they_live() {
    let scene = Scene::going("without");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], true);
    scene.leave(&["--without-spaces"]).done();
    // An app makes the space again where they are now.
    found(
        &scene.other.store(),
        &scene.did,
        &own,
        &[&scene.stays],
        true,
    );
    write(&scene.here(), &scene.stays, &own, "since", "hello", &[]);
    assert!(
        owed_elsewhere(&scene.here()).contains(&(scene.stays.clone(), own)),
        "the host is never told: {:?}",
        scene.here().space_owed(10).unwrap()
    );
}

#[test]
fn someone_let_in_while_the_move_is_half_done_is_heard_once_it_is_done() {
    let scene = Scene::coming("let-in");
    let own = scene.own();
    found(&scene.other.store(), &scene.did, &own, &[FAR], true);
    scene.copy().done();
    enrol(&scene.other.store(), &own, &[&scene.stays]);
    write(&scene.here(), &scene.stays, &own, "one", "hello", &[]);
    // The finish sees that the space has changed, and asks for another copy.
    assert!(!scene.finish().ok);
    scene.copy().done();
    scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    let known = members(&scene.here(), &own).unwrap();
    assert!(known.contains(&scene.stays), "{known:?}");
    assert!(
        writer_at(&scene.here(), &own, &scene.stays).is_some()
            || !scene.here().space_owed(10).unwrap().is_empty(),
        "they may write here, wrote, and are in no list of writers"
    );
}
