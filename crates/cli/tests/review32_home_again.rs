//! The last run of a move, run again when the move is long done, or with other
//! flags than the one before it.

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

/// The move is made, what was brought is deleted here since, and the account is
/// deactivated here, as also a `move-out` that is stopped leaves it. The command
/// that finished the move is in the shell's history.
#[test]
fn a_second_run_long_after_the_move_brings_nothing_back() {
    let scene = Scene::coming("long-after");
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "secret", "x", &[]);
    write(&there, &scene.did, &far, "secret", "x", &[]);
    drop(there);
    scene.copy().done();
    scene.finish().done();
    let here = scene.here();
    wipe(&here, &scene.did, &far);
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    drop(here);
    scene
        .run(vec!["deactivate", "here.db", &scene.did], &[])
        .done();
    let ran = scene.finish();
    let here = scene.here();
    assert_eq!(
        (notes(&here, &scene.did, &far), members(&here, &own)),
        (Vec::<String>::new(), None),
        "what was deleted here is here again. All that was said is:\n{}",
        ran.said
    );
}

/// The answer to the last request of a `move-out --without-spaces` is lost, and
/// it is run again without that flag. What was never sent is then taken for what
/// went along.
#[test]
fn a_move_out_finished_without_its_flag_lets_go_of_nothing_it_did_not_send() {
    let scene = Scene::going("flag-lost");
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    write(&here, &scene.did, &own, "first", "x", &[]);
    write(&here, &scene.did, &far, "first", "x", &[]);
    drop(here);
    scene.leave(&[]).done();
    // Home, with nothing changed there since.
    scene.copy().done();
    scene.finish().done();
    let here = scene.here();
    write(&here, &scene.did, &own, "letters", "years", &[]);
    write(&here, &scene.did, &far, "letters", "years", &[]);
    drop(here);
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.server.activateAccount").then(|| {
            other.answer(req);
            Reply::error(500, "InternalServerError", "no")
        })
    });
    assert!(!scene.leave(&["--without-spaces"]).ok);
    scene.other.straight();
    let store = scene.other.store();
    write(&store, &scene.did, &own, "new", "x", &[]);
    write(&store, &scene.did, &far, "new", "x", &[]);
    drop(store);
    let ran = scene.leave(&[]);
    let home = scene.copy();
    let here = scene.here();
    assert!(
        notes(&here, &scene.did, &far).contains(&"letters".to_owned())
            && notes(&here, &scene.did, &own).contains(&"letters".to_owned()),
        "what was written here and never sent is replaced unasked. All that was said is:\n{}\n{}",
        ran.said,
        home.said
    );
}

/// The first run brought all of it, some was deleted there since, and the last run
/// is told `--without-spaces`, as is offered when a space cannot be had.
#[test]
fn what_was_brought_and_is_then_to_be_left_there_is_not_here_without_a_word() {
    let scene = Scene::coming("left-late");
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "secret", "x", &[]);
    write(&there, &scene.did, &far, "secret", "x", &[]);
    drop(there);
    scene.copy().done();
    // Both are deleted there before the move is finished.
    let there = scene.other.store();
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
    wipe(&there, &scene.did, &far);
    drop(there);
    let second = [&["--without-spaces"], &TOKEN[..]].concat();
    let ran = scene.run(scene.in_args(), &second);
    let here = scene.here();
    let found = (
        members(&here, &own),
        notes(&here, &scene.did, &own),
        notes(&here, &scene.did, &far),
    );
    assert!(
        found == (None, vec![], vec![]) || ran.said.contains(&far),
        "live here now is {found:?}, and all that was said is:\n{}",
        ran.said
    );
}

/// The directory takes the operation, and its answer is lost. The account is
/// still active where it was, and deletes a space of its own there before the
/// command is run again, as it says to.
#[test]
fn what_was_deleted_there_before_the_move_is_finished_is_not_here_without_a_word() {
    let scene = Scene::coming("answer-lost");
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "secret", "x", &[]);
    write(&there, &scene.did, &far, "secret", "x", &[]);
    drop(there);
    scene.copy().done();
    let (taken, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            taken.take(&did, solarpds_drisl::from_json(&req.body).unwrap());
        }
        (taken.log(&did).len() > 1)
            .then(|| Reply::error(500, "InternalServerError", "Internal Server Error"))
    });
    assert!(!scene.finish().ok);
    scene.directory.straight();
    let there = scene.other.store();
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
    drop(there);
    let said = scene.finish().done();
    let here = scene.here();
    let found = (members(&here, &own), notes(&here, &scene.did, &own));
    assert!(
        found == (None, vec![]) || said.contains(&own),
        "{own} was deleted, and live here now is {found:?}. All that was said is:\n{said}"
    );
}
