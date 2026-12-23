//! A space of one's own that went along and was not brought home, and is made
//! again here.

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

/// Who is let in to the space that is made anew.
const LATER: &str = "did:plc:laterlaterlaterlaterlate";

#[test]
fn a_space_made_anew_at_home_does_not_have_the_records_from_before_it_left() {
    let scene = Scene::going("made-anew");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(
        &scene.here(),
        &scene.did,
        &own,
        "secret",
        "not for you",
        &[],
    );
    scene.leave(&[]).done();
    // It is deleted where it went, with all that was in it.
    let there = scene.other.store();
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
    drop(there);
    let flags = ["--without-spaces"];
    let mut said = scene.run(scene.in_args(), &flags).done();
    said += &scene
        .run(scene.in_args(), &[&flags[..], &TOKEN].concat())
        .done();
    let here = scene.here();
    assert_eq!(members(&here, &own), None, "there is no such space here");
    // A name that is free, as it looks. Somebody else is let in.
    found(&here, &scene.did, &own, &[LATER], false);
    let found = notes(&here, &scene.did, &own);
    assert!(
        found.is_empty(),
        "{LATER} can read {found:?} in a space that was made a moment ago. The moves said:\n{said}"
    );
}
