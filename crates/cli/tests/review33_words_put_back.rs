//! A copy of the store is put back, and its owner does what `docs/power.md` and
//! the commands themselves say to do then. What is printed on the way is held
//! against what is in both stores at that moment.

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
mod review32_leave;

use mover::*;
use review31_moving::Scene;
use review32_leave::{pasted, printed};

/// Runs a command on the store that is here.
fn run(scene: &Scene, args: &[&str]) -> Ran {
    Ran::of(&solarpds(&scene.dir, args).output().unwrap())
}

/// Puts by a copy of the store as `docs/power.md` says to: wound down, and only
/// its file, since no blob is needed for what is asked here.
fn put_by(scene: &Scene) {
    run(scene, &["wind-down", "here.db"]).done();
    std::fs::copy(scene.dir.file("here.db"), scene.dir.file("copy.db")).unwrap();
    run(scene, &["wake", "here.db", "--trust-clock"]).done();
}

/// Puts that copy back, with nothing of the later store left beside it, and wakes
/// it: the first step of what is to be done then.
fn put_back(scene: &Scene) {
    for beside in ["here.db-wal", "here.db-shm"] {
        let _ = std::fs::remove_file(scene.dir.file(beside));
    }
    std::fs::copy(scene.dir.file("copy.db"), scene.dir.file("here.db")).unwrap();
    run(scene, &["wake", "here.db", "--trust-clock"]).done();
}

/// The third step: the account is deactivated and the move-out made once more.
fn out_once_more(scene: &Scene) -> Ran {
    run(scene, &["deactivate", "here.db", &scene.did]).done();
    scene.leave(&[])
}

/// The account moved away, wrote one more note at the new server, and the store
/// here was put back. Everything that is here is at the new server, and more. The
/// move-out that is to be made once more says that the new server does not have
/// all of it, and to wait until it has; that never comes, and the space stays with
/// a host that no writer elsewhere is meant to have any more.
#[test]
fn a_move_out_made_once_more_does_not_wait_for_what_the_new_server_has() {
    let scene = Scene::going("r33-words-back-used");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], true);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    put_by(&scene);
    scene.leave(&[]).done();
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "after", &[]);
    put_back(&scene);

    let first = out_once_more(&scene);
    // It is told to run it again as it is, once the new server has them. It has.
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
    assert_eq!(notes(&there, &scene.did, &own), ["one", "two"]);
    let again = scene.leave(&[]);
    assert!(
        again.ok
            || !again
                .said
                .contains("does not have all that is here of them"),
        "the new server has all that is here and one more, and still it is said that it has \
         not. First:\n{}\nand then:\n{}",
        first.said,
        again.said
    );
}

/// The same with nothing changed anywhere since: the command goes through, and
/// says of what is the same at both servers that it never went to the other.
#[test]
fn what_went_to_the_new_server_is_not_said_to_be_nowhere_else() {
    let scene = Scene::going("r33-words-back-same");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "one", "hello", &[]);
    put_by(&scene);
    scene.leave(&[]).done();
    put_back(&scene);

    let ran = out_once_more(&scene);
    assert_eq!(
        records(&scene.here(), &scene.did, &far),
        records(&scene.other.store(), &scene.did, &far),
        "the two have the same"
    );
    assert!(
        !ran.said.contains("it did not go to"),
        "what is here is at the new server word for word: {}",
        ran.said
    );
}

/// The copy is from before the account came here. Whoever does what each command
/// says to do next goes round in a circle, with an account that is active nowhere.
#[test]
fn an_account_that_came_after_the_copy_is_not_sent_round_in_a_circle() {
    let scene = Scene::coming("r33-words-back-came");
    put_by(&scene);
    scene.copy().done();
    scene.finish().done();
    put_back(&scene);

    let first = scene.copy();
    let second = scene.finish();
    let third = pasted(&scene.dir, &printed(&first.said, "solarpds activate"));
    let anywhere = [scene.here(), scene.other.store()]
        .iter()
        .any(|store| active(store, &scene.did) == Some(true));
    let ways_on = [
        "finish it by running move-in again with --token",
        "run move-in without --token first",
        "no account",
    ];
    let circle = [&first, &second, &third]
        .iter()
        .zip(ways_on)
        .all(|(ran, way)| !ran.ok && ran.said.contains(way));
    assert!(
        anywhere || !circle,
        "it is active at neither server. Without a code:\n{}\nas that says, with one:\n{}\nand \
         the other thing it says:\n{}",
        first.said,
        second.said,
        third.said
    );
}
