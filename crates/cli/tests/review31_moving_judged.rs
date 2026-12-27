//! What the judge of the review31_moving tests found beside them: what is here
//! from before the account left, and what becomes of it when the account comes
//! home by another way than those tests take.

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
use solarpds_repo::plc;

/// Someone who is in none of the spaces before they are made again.
const LATER: &str = "did:plc:laterlaterlaterlaterlate";

/// Takes the account's repos in spaces out of the other server's store, as if
/// it had never had one, or had let them go once they were empty.
fn no_repos_there(scene: &Scene) {
    let db = rusqlite::Connection::open(&scene.other.db).unwrap();
    db.execute(
        "DELETE FROM space_repo WHERE account = (SELECT id FROM account WHERE did = ?1)",
        [&scene.did],
    )
    .unwrap();
}

#[test]
fn a_space_made_again_away_from_home_does_not_get_its_old_records_back() {
    let scene = Scene::going("made-again");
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
    // It is deleted there, and made again for somebody else. The reference
    // keeps nothing of the repo, and publishes nothing unless it is asked to.
    let there = scene.other.store();
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
    found(&there, &scene.did, &own, &[LATER], false);
    drop(there);
    no_repos_there(&scene);

    // A server that was put back to a copy from before the first record looks the same, so
    // the account is asked (`review42_nothing_written_yet_in_the_copy.rs`), and nothing is
    // changed until it has answered.
    scene
        .copy()
        .stopped(&["has it with nothing of", "--replace-space", &own]);
    assert_eq!(members(&scene.here(), &own), None);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["secret"]);
    let chosen = ["--replace-space", own.as_str()];
    let said = scene.run(scene.in_args(), &chosen).done() + &scene.finish().done();
    let here = scene.here();
    assert_eq!(members(&here, &own), Some(vec![LATER.to_owned()]));
    let found = notes(&here, &scene.did, &own);
    assert!(
        found.is_empty(),
        "{LATER} can read {found:?} now; the moves home said:\n{said}"
    );
}

#[test]
fn the_second_run_does_not_replace_who_is_in_a_space_that_stayed_here() {
    let scene = Scene::going("second-run");
    let own = scene.own();
    let who = [FAR, &scene.stays];
    found(&scene.here(), &scene.did, &own, &who, false);
    let before = members(&scene.here(), &own);
    let said = scene.leave(&["--without-spaces"]).done();
    says(&said, "is still here, as --without-spaces asks");
    // The other server has none of them when the first run looks, and an app
    // makes the one it knows there before the second.
    scene.copy().done();
    found(&scene.other.store(), &scene.did, &own, &[], false);
    let ran = scene.finish();
    assert_eq!(
        members(&scene.here(), &own),
        before,
        "the members that stayed here are gone, and all that was said is:\n{}",
        ran.said
    );
}

#[test]
fn what_never_went_further_is_not_taken_for_deleted() {
    // From the server it went to, the account goes on to a third with a tool
    // that knows nothing of spaces, and comes home from there. What is here is
    // the last copy there is, and that the third server has none says nothing.
    let scene = Scene::going("third");
    let far = scene.far();
    write(
        &scene.here(),
        &scene.did,
        &far,
        "letters",
        "years of them",
        &[],
    );
    scene.leave(&[]).done();
    let there = scene.other.store();
    let mut state = scene.directory.state(&scene.did);
    let service = state
        .services
        .iter_mut()
        .find(|(name, _)| name == plc::PDS_SERVICE);
    service.unwrap().1.endpoint = "https://third.test".into();
    let log = scene.directory.log(&scene.did);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let key = there.plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &key).unwrap();
    scene.directory.take(&scene.did, op);
    drop(there);
    no_repos_there(&scene);

    let ran = scene.copy();
    if ran.ok {
        scene.finish();
    }
    assert_eq!(
        notes(&scene.here(), &scene.did, &far),
        ["letters"],
        "the last copy is deleted, and all that was said is:\n{}",
        ran.said
    );
}
