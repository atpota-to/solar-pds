//! What held of the commands that `move-in` prints where the old server does not let the
//! account in: somebody was away when a copy of the store was made and has come home
//! since, the copy was put back, and what is printed is run as it is printed, sooner or
//! later.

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
use solarpds_repo::plc;

/// Somebody who left, was away when the copy was made, wrote in her space there and came
/// home; and a store that was put back to that copy.
fn put_back(name: &str) -> Scene {
    let scene = Scene::going(name);
    let run = |line: &str| pasted(&scene.dir, line).done();
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "while away", &[]);
    scene.copy().done();
    scene.finish().done();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    scene
}

fn refused() -> Reply {
    let words = "Invalid identifier or password";
    Reply::error(401, "AuthenticationRequired", words)
}

fn ill() -> Reply {
    Reply::error(502, "BadGateway", "Bad gateway")
}

#[track_caller]
fn has_all(scene: &Scene, said: &str) {
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{said}");
    let has = notes(&here, &scene.did, &scene.own());
    assert_eq!(has, ["one", "two"], "{said}");
    assert_eq!(active(&scene.other.store(), &scene.did), Some(false));
}

/// The command that is printed for a wrong password, run with the right one.
#[test]
fn what_is_printed_after_a_refusal_brings_all_of_it_with_the_right_password() {
    let scene = put_back("r37-held-refused");
    scene.other.twist(|_| Some(refused()));
    let said = scene.copy_by_did().stopped(&["Invalid identifier"]);
    scene.other.straight();
    let ran = pasted(&scene.dir, &printed(&said, "solarpds move-in")).done();
    has_all(&scene, &ran);
}

/// The one that is printed while the other server is silent, run once it answers.
#[test]
fn what_is_printed_while_it_sleeps_brings_all_of_it_once_it_answers() {
    let scene = put_back("r37-held-asleep");
    scene.other.twist(|_| Some(ill()));
    let said = scene
        .copy_by_did()
        .stopped(&["502", "run this same command again"]);
    scene.other.straight();
    let ran = pasted(&scene.dir, &printed(&said, "solarpds move-in")).done();
    has_all(&scene, &ran);
}

/// By an address, she is told the DID to give, and with that to wait.
#[test]
fn whoever_signs_in_by_an_address_is_told_to_wait_as_well() {
    let scene = put_back("r37-held-address");
    scene.other.twist(|_| Some(ill()));
    let mut args = scene.in_args();
    args[5] = "mover@example.com";
    let give = format!("--handle {}", scene.did);
    scene.run(args.clone(), &[]).stopped(&["502", &give]);
    args[5] = &scene.did;
    let said = scene.run(args, &[]).stopped(&["is only asleep"]);
    scene.other.straight();
    let ran = pasted(&scene.dir, &printed(&said, "solarpds move-in")).done();
    has_all(&scene, &ran);
}

/// The directory names another server by the time that the command is run: she is not to
/// be active at two.
#[test]
fn what_was_printed_does_nothing_once_the_identity_names_another_server() {
    let scene = put_back("r37-held-elsewhere");
    scene.other.twist(|_| Some(ill()));
    let said = scene.copy_by_did().stopped(&["502"]);
    let mut state = scene.directory.state(&scene.did);
    state.services[0].1.endpoint = "https://elsewhere.test".to_owned();
    let prev = plc::cid(scene.directory.log(&scene.did).last().unwrap()).unwrap();
    let ours = scene.here().plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    scene.directory.take(&scene.did, op);
    let line = printed(&said, "solarpds move-in");
    let ran = pasted(&scene.dir, &line).stopped(&["502"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(false), "{ran}");
}

/// The command that is printed is run twice at the same time.
#[test]
fn two_runs_of_it_at_once_bring_all_of_it() {
    let scene = put_back("r37-held-twice");
    let said = scene.copy().stopped(&["This finishes the move"]);
    let line = printed(&said, "solarpds move-in");
    let both = std::thread::scope(|scope| {
        let runs = [(); 2].map(|()| scope.spawn(|| pasted(&scene.dir, &line).said));
        runs.map(|run| run.join().unwrap()).join("\n\n")
    });
    has_all(&scene, &both);
}
