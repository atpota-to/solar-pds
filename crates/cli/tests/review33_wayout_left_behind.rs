//! A space of one's own that is left as it is at both servers. What others here
//! wrote in it, while its host was this server, is told to nobody after the
//! move: at the server that is the host from then on it is not among what there
//! is to read, until they write again.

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

/// Moves to the other server and home again, with a space of one's own that has
/// stayed there from the first time, and has the one who stays here write in it.
/// Then goes back with `more`, and says what the run said if what was written is
/// neither there nor on its way.
fn is_heard_after(name: &str, more: &dyn Fn(&str) -> Vec<String>) {
    let scene = Scene::going(name);
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    write(&scene.here(), &scene.did, &own, "two", "at home", &[]);
    write(&scene.here(), &scene.stays, &own, "guest", "a letter", &[]);
    let heard = writer_at(&scene.here(), &own, &scene.stays);
    assert!(heard.is_some(), "the host has heard of it");

    let more = more(&own);
    let more: Vec<&str> = more.iter().map(String::as_str).collect();
    let said = scene.leave(&more).done();
    // The space is there, with the one who stays among its members.
    let there = scene.other.store();
    assert!(members(&there, &own).is_some_and(|all| all.contains(&scene.stays)));
    let owed = owed_elsewhere(&scene.here());
    assert!(
        writer_at(&there, &own, &scene.stays) == heard
            || owed.contains(&(scene.stays.clone(), own.clone())),
        "{}'s letter is not known where the space is now, and nobody is to tell that server. \
         The run said:\n{said}",
        scene.stays
    );
}

#[test]
fn others_here_are_heard_in_a_space_that_was_left_as_it_is() {
    is_heard_after("left-one", &|own| {
        vec!["--leave-space".to_owned(), own.to_owned()]
    });
}

#[test]
fn others_here_are_heard_after_a_move_without_spaces() {
    is_heard_after("left-all", &|_| vec!["--without-spaces".to_owned()]);
}

/// The same with the space sent again: it is not a matter of where they are.
#[test]
fn others_here_are_heard_in_a_space_that_went_along() {
    is_heard_after("left-none", &|_| Vec::new());
}
