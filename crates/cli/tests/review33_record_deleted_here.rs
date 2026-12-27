//! A space of the account's own that was deleted here, once the account has moved
//! on from here: what is left of it in this store, and what the way home makes of
//! that. Nothing of it is here any more, so what the other server has of a space
//! of that name is all there is of it.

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

/// Deletes a space here, as an app does.
fn delete(scene: &Scene, uri: &str) {
    let here = scene.here();
    let hosted = here.hosted_space(space(uri)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
}

/// Somebody who was at the other server with a space of her own, came home with
/// it, and has deleted it here since.
fn home_and_deleted(name: &str) -> Scene {
    let scene = Scene::going(name);
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "letters", "years", &[]);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    delete(&scene, &own);
    scene
}

/// The other server does not take the deletion, and says so. She lives there
/// with the space as it is, and comes home: it is to come with her, or to be
/// asked about. What it is not is newer here.
#[test]
fn what_the_other_server_still_has_of_it_comes_home() {
    let scene = home_and_deleted("deleted-kept-there");
    let own = scene.own();
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.deleteSpace")
            .then(|| Reply::error(500, "InternalServerError", "not now"))
    });
    let said = scene.leave(&[]).done();
    says(&said, "still has it from before");
    scene.other.straight();
    let there = scene.other.store();
    assert_eq!(notes(&there, &scene.did, &own), ["letters"]);
    assert!(members(&there, &own).is_some());

    let ran = scene.copy();
    let said = ran.said.clone();
    ran.done();
    let brought = notes(&scene.here(), &scene.did, &own);
    assert!(
        brought == ["letters"],
        "the space is live here with {:?} and has {brought:?} in it, where {} has \
         [\"letters\"]:\n{said}",
        members(&scene.here(), &own),
        scene.other.url
    );
}

/// The same, to the end: home, and away again. Neither server has the letters
/// then, and nobody was asked.
#[test]
fn what_the_other_server_still_has_of_it_is_not_lost_on_the_way_home_and_back() {
    let scene = home_and_deleted("deleted-lost");
    let own = scene.own();
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.deleteSpace")
            .then(|| Reply::error(500, "InternalServerError", "not now"))
    });
    scene.leave(&[]).done();
    scene.other.straight();
    let mut said = scene.copy().done();
    said += &scene.finish().done();
    said += &scene.leave(&[]).done();
    let left = [&scene.here(), &scene.other.store()].map(|at| notes(at, &scene.did, &own));
    assert!(
        left.iter().any(|notes| notes == &["letters"]),
        "nobody has the letters any more, {left:?}, and nothing asked:\n{said}"
    );
}

/// Deleted here and there, and then made again there, where she lives. Nothing is
/// here of it, so there is nothing to ask when she comes home.
#[test]
fn one_that_is_made_again_at_the_other_server_comes_home_without_a_question() {
    let scene = Scene::going("deleted-made-again");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "letters", "years", &[]);
    delete(&scene, &own);
    scene.leave(&[]).done();
    let there = scene.other.store();
    assert_eq!(members(&there, &own), None);
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "new", "one line", &[]);
    drop(there);
    assert_eq!(members(&scene.here(), &own), None);
    assert_eq!(notes(&scene.here(), &scene.did, &own), [""; 0]);
    let ran = scene.copy();
    assert!(
        ran.ok,
        "it is asked about, and what it says is here is not:\n{}",
        ran.said
    );
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["new"]);
}

/// And the same where it had been at the other server before it was deleted.
#[test]
fn one_that_was_known_there_and_is_made_again_there_comes_home_without_a_question() {
    let scene = home_and_deleted("deleted-known-made-again");
    let own = scene.own();
    let said = scene.leave(&[]).done();
    says(&said, "is deleted there too");
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "new", "one line", &[]);
    drop(there);
    let ran = scene.copy();
    assert!(
        ran.ok,
        "it is asked about, and what it says is here is not:\n{}",
        ran.said
    );
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["new"]);
}
