//! Who is let in to a space of the account's own while it is on its way here, once
//! the directory names this server. Until the account is active here its owner goes
//! on where they were: they take something out of a space, and then let somebody
//! in. That somebody is not to find here what was taken out before they came.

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
use review32_home::wipe;

fn ill() -> Reply {
    Reply::error(500, "InternalServerError", "Internal Server Error")
}

/// Someone on their way here with a space of their own, in which there are letters
/// to one person. The first run of the move is done. The space does not publish its
/// policy or its members: one that does has records of those in its owner's repo,
/// which is then never empty.
fn with_letters(name: &str) -> Scene {
    let scene = Scene::coming(name);
    let own = scene.own();
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "letters", "to one person", &[]);
    scene.copy().done();
    scene
}

/// Has the second run stop once the directory has taken the operation, without
/// having heard that it did.
fn taken_unheard(scene: &Scene) {
    let (taken, did) = (scene.directory.clone(), scene.did.clone());
    let moves = scene.directory.log(&scene.did).len();
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            taken.take(&did, solarpds_drisl::from_json(&req.body).unwrap());
        }
        (taken.log(&did).len() > moves).then(ill)
    });
    scene.finish().stopped(&["run this same command again"]);
    scene.directory.straight();
}

/// Whoever was let in after the letters were taken out does not read them here.
#[track_caller]
fn newcomer_reads_no_letters(scene: &Scene, said: &str) {
    let (here, own) = (scene.here(), scene.own());
    assert_eq!(active(&here, &scene.did), Some(true), "{said}");
    let members = members(&here, &own).unwrap_or_default();
    let notes = notes(&here, &scene.did, &own);
    let reads = members.contains(&scene.stays) && notes.iter().any(|note| note == "letters");
    assert!(
        !reads,
        "live here, and open to {members:?}, is {notes:?}. The letters were deleted at the old \
         server before {} was let in. All that was said is:\n{said}",
        scene.stays
    );
}

/// The directory's answer was lost. Before the command is run again, as it says to,
/// the letters are deleted where the account still is, and somebody else is let in.
#[test]
fn who_is_let_in_after_a_space_was_emptied_reads_nothing_of_before() {
    let scene = with_letters("emptied");
    taken_unheard(&scene);
    let (there, own) = (scene.other.store(), scene.own());
    wipe(&there, &scene.did, &own);
    enrol(&there, &own, &[&scene.stays]);
    let said = scene.finish().done();
    newcomer_reads_no_letters(&scene, &said);
}

/// The same, but something was written there for the one who was let in, and the old
/// server does not give the repo when it is asked for it.
#[test]
fn who_is_let_in_reads_nothing_of_before_when_the_repo_cannot_be_had() {
    let scene = with_letters("no-repo");
    taken_unheard(&scene);
    let (there, own) = (scene.other.store(), scene.own());
    wipe(&there, &scene.did, &own);
    write(&there, &scene.did, &own, "welcome", "to both", &[]);
    enrol(&there, &own, &[&scene.stays]);
    scene
        .other
        .twist(|req| (req.nsid == "com.atproto.space.getRepo").then(ill));
    let said = scene.finish().done();
    newcomer_reads_no_letters(&scene, &said);
}

/// All in one run, with nothing lost: it happens there between the second run's look
/// at the spaces and its last one.
#[test]
fn who_is_let_in_while_the_second_run_works_reads_nothing_of_before() {
    let scene = with_letters("meanwhile");
    let (directory, did, own) = (scene.directory.clone(), scene.did.clone(), scene.own());
    let (other, newcomer) = (scene.other.clone(), scene.stays.clone());
    let mut done = false;
    scene.other.twist(move |_| {
        if !done && directory.log(&did).len() > 1 {
            done = true;
            let there = other.store();
            wipe(&there, &did, &own);
            enrol(&there, &own, &[&newcomer]);
        }
        None
    });
    let said = scene.finish().done();
    newcomer_reads_no_letters(&scene, &said);
}
