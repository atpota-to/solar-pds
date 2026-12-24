//! Something is written at the old server while it is asked for the spaces: after
//! it has said where each repo stands, and before it gives the repo. What is kept
//! of the space is to be what came here, or whoever goes back later is asked what
//! nobody but the store can know.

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

/// She goes on writing at the old server until the directory names this one, comes
/// here with all of it, writes here, and goes back. Nothing is in the way of that.
#[test]
fn whoever_wrote_while_the_repo_was_copied_goes_back_without_a_question() {
    let scene = Scene::coming("written-between");
    let far = scene.far();
    write(&scene.other.store(), &scene.did, &far, "first", "x", &[]);
    let (other, did, uri) = (scene.other.clone(), scene.did.clone(), far.clone());
    let mut n = 0;
    scene.other.twist(move |req| {
        if req.nsid == "com.atproto.space.getRepo" {
            n += 1;
            write(&other.store(), &did, &uri, &format!("then-{n}"), "x", &[]);
        }
        None
    });
    let first = scene.copy().done();
    let last = scene.finish().done();
    scene.other.straight();
    let there = notes(&scene.other.store(), &scene.did, &far);
    assert_eq!(
        notes(&scene.here(), &scene.did, &far),
        there,
        "{first}{last}"
    );
    write(&scene.here(), &scene.did, &far, "here", "x", &[]);
    let ran = scene.leave(&[]);
    assert!(
        ran.ok,
        "all that is there came here, and nothing was done there since:\n{}",
        ran.said
    );
}
