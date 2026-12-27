//! Someone leaves, does something with a space where they went, and comes
//! home. What they deleted there is not to come back here, and what they were
//! told stays here is to be here still.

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

/// Someone who is in none of the spaces before they are made again.
const LATER: &str = "did:plc:laterlaterlaterlaterlate";

/// Deletes a space of the account's own at the other server.
fn delete_there(scene: &Scene, uri: &str) {
    let there = scene.other.store();
    let hosted = there.hosted_space(space(uri)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
}

#[test]
fn a_space_deleted_away_from_home_is_empty_when_it_is_made_again() {
    let scene = Scene::going("deleted-away");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], true);
    write(
        &scene.here(),
        &scene.did,
        &own,
        "secret",
        "not for you",
        &[],
    );
    scene.leave(&[]).done();
    delete_there(&scene, &own);
    let said = scene.copy().done() + &scene.finish().done();
    // An app makes the one space it knows again, for somebody else.
    found(&scene.here(), &scene.did, &own, &[LATER], true);
    let found = notes(&scene.here(), &scene.did, &own);
    assert!(
        found.is_empty(),
        "{found:?} are back, for whoever is let in now; the moves home said:\n{said}"
    );
}

#[test]
fn a_space_deleted_here_and_made_again_here_is_empty() {
    // The same without a move, which is as it should be.
    let scene = Scene::going("deleted-here");
    let own = scene.own();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], true);
    write(&here, &scene.did, &own, "secret", "not for you", &[]);
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    found(&here, &scene.did, &own, &[LATER], true);
    assert_eq!(notes(&here, &scene.did, &own), Vec::<String>::new());
}

#[test]
fn a_repo_that_the_other_server_has_no_more_does_not_come_back() {
    // The records were deleted there, and the server let the empty repo go
    // after three days, as proposal 0016 says it may.
    let scene = Scene::going("collected");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "secret", "regretted", &[]);
    scene.leave(&[]).done();
    let db = rusqlite::Connection::open(&scene.other.db).unwrap();
    db.execute(
        "DELETE FROM space_repo WHERE account = (SELECT id FROM account WHERE did = ?1)",
        [&scene.did],
    )
    .unwrap();
    drop(db);
    let said = scene.copy().done() + &scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    let found = notes(&scene.here(), &scene.did, &far);
    assert!(
        found.is_empty(),
        "{found:?} are served again; the moves home said:\n{said}"
    );
}

#[test]
fn what_was_said_to_stay_here_is_not_replaced_without_a_word() {
    let scene = Scene::going("stays");
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR, &scene.stays], false);
    write(&here, &scene.did, &own, "letters", "years of them", &[]);
    write(&here, &scene.did, &far, "letters", "years of them", &[]);
    drop(here);
    let said = scene.leave(&["--without-spaces"]).done();
    says(&said, "is still here, as --without-spaces asks");

    // The other server has spaces too by now, and an app uses the same ones.
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[], false);
    write(&there, &scene.did, &own, "new", "one line", &[]);
    write(&there, &scene.did, &far, "new", "one line", &[]);
    drop(there);

    let copied = scene.copy();
    let here = scene.here();
    let left = [&own, &far].map(|uri| notes(&here, &scene.did, uri));
    let kept = left.iter().all(|notes| notes.contains(&"letters".into()));
    assert!(
        kept,
        "of the letters that stayed here, {left:?} are left, the members of the space are {:?}, \
         and all that was said is:\n{}",
        members(&here, &own),
        copied.said
    );
}

#[test]
fn an_empty_space_deleted_between_the_two_runs_stays_deleted() {
    let scene = Scene::coming("between");
    let own = scene.own();
    // One that publishes nothing and that its authority never wrote in, so
    // that there is no repo of theirs in it.
    found(&scene.other.store(), &scene.did, &own, &[FAR], false);
    scene.copy().done();
    delete_there(&scene, &own);
    let ran = scene.finish();
    if !ran.ok {
        scene.copy().done();
        scene.finish().done();
    }
    let alive = members(&scene.here(), &own);
    assert_eq!(alive, None, "it is a space again, with these members");
}
