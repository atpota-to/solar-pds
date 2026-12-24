//! After this store was put back from a copy, the steps in docs/power.md have
//! the move that an account left by run once more. If the account has written
//! in one of its spaces since, that run never ends well, whatever it says to do,
//! and what it says of the others who write there is not so.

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
use review31_moving::{Scene, owed_elsewhere};
use review32_leave::pasted;

/// Somebody who has left with a space of her own and written in it since, and a
/// store that was put back to a copy from before. All the steps are done, up to
/// the move that is to be run again.
fn put_back(name: &str) -> (Scene, String) {
    let scene = Scene::going(name);
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    let picture: &[&[u8]] = &[b"a picture"];
    write(&scene.here(), &scene.did, &own, "one", "before", picture);
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp -r here.db here.db.blobs copy/");
    run("solarpds wake here.db");
    scene.leave(&[]).done();
    write(&scene.other.store(), &scene.did, &own, "two", "since", &[]);
    run("rm -rf here.db here.db-* here.db.blobs && cp -r copy/. .");
    run("solarpds wake here.db");
    run("solarpds spaces check here.db");
    let said = run("solarpds spaces renew here.db --trust-clock");
    says(&said, "and then the move-out that it left by once more");
    run(&format!("solarpds deactivate here.db {}", scene.did));
    (scene, own)
}

/// The space was not deleted there, so what is said to do is to run it again as
/// it is.
#[test]
fn the_move_that_somebody_left_by_goes_through_as_it_is_said_to() {
    let (scene, own) = put_back("put-back");
    let first = scene.leave(&[]);
    let there = notes(&scene.other.store(), &scene.did, &own);
    assert_eq!(there, ["one", "two"], "all that is here is there");
    let again = scene.leave(&[]);
    assert!(
        first.ok || again.ok || !first.said.contains("if not, run it again as it is"),
        "it was run again as it is, and ends as it did:\n{}",
        again.said
    );
    // What it says instead does it, and changes nothing where the account is.
    says(&first.said, &format!("`--let-go {own}`"));
    let is = || {
        let there = scene.other.store();
        (members(&there, &own), notes(&there, &scene.did, &own))
    };
    let before = is();
    scene.leave(&["--let-go", &own]).done();
    assert_eq!(is(), before);
    assert_eq!(members(&scene.here(), &own), None);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
}

/// Whoever stays here writes in the space while it is still here.
#[test]
fn what_is_said_of_the_others_who_write_there_is_so() {
    let (scene, own) = put_back("put-back-others");
    let ran = scene.leave(&[]);
    assert!(members(&scene.here(), &own).is_some(), "it is still here");
    write(&scene.here(), &scene.stays, &own, "guest", "a letter", &[]);
    let told = owed_elsewhere(&scene.here()).contains(&(scene.stays.clone(), own));
    assert!(
        !told || !ran.said.contains("does not reach"),
        "what others here write in it is told to the server it is at now, and the run said:\n{}",
        ran.said
    );
}
