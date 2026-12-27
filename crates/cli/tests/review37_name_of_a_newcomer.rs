//! Somebody has an account here that whoever runs this server has deactivated. They have
//! a rotation key of their own, and have the directory say that they go by the name of
//! somebody who is just moving in. Nobody has to be asked for that.
//!
//! The second run of `move-in` takes whoever the directory has that name for, where the old
//! server does not let the newcomer in. It is the newcomer's own command, as it was
//! printed, and the newcomer mistyped the password or the old server does not answer.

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
use review32_leave::pasted;
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};

/// Somebody is on the way here, `mover.test`, and has a code. `stays` lives here, is
/// deactivated, and says that they are `mover.test`.
fn two(name: &str) -> Scene {
    let scene = Scene::coming(name);
    scene.copy().done();
    let line = format!("solarpds deactivate here.db {}", scene.stays);
    pasted(&scene.dir, &line).done();
    // A key of their own, as `create-account --recovery-key` gives, and then the name.
    let own = SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap();
    let ours = scene.here().plc_rotation_key().unwrap();
    let mut state = scene.directory.state(&scene.stays);
    state.rotation_keys.insert(0, own.public().to_did_key());
    publish(&scene, &state, &ours);
    state.also_known_as = vec!["at://mover.test".to_owned()];
    publish(&scene, &state, &own);
    scene
}

/// Has the directory say this of the one who stays.
fn publish(scene: &Scene, state: &plc::State, key: &SigningKey) {
    let log = scene.directory.log(&scene.stays);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), key).unwrap();
    scene.directory.take(&scene.stays, op);
    plc::check_log(&scene.stays, &scene.directory.log(&scene.stays)).unwrap();
}

/// Which name an account has at this server.
fn name_here(scene: &Scene, did: &str) -> Option<String> {
    scene.here().account(did).unwrap().unwrap().handle
}

fn refused() -> Reply {
    let words = "Invalid identifier or password";
    Reply::error(401, "AuthenticationRequired", words)
}

/// The newcomer's second run finds the old server silent.
#[test]
fn the_newcomers_second_run_lets_nobody_else_back_in() {
    let scene = two("r37-silent");
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    let said = scene.finish().stopped(&["502"]);
    assert_eq!(
        active(&scene.here(), &scene.stays),
        Some(false),
        "the newcomer, {}, ran the second run and was told this:\n{said}",
        scene.did
    );
}

/// The newcomer mistypes the password in the second run, and then gives the right one.
#[test]
fn a_mistyped_password_gives_nobody_the_newcomers_name() {
    let scene = two("r37-mistyped");
    scene.other.twist(|_| Some(refused()));
    let first = scene.finish().stopped(&["Invalid identifier or password"]);
    scene.other.straight();
    let has = name_here(&scene, &scene.stays);
    let last = scene.finish();
    assert!(
        last.ok,
        "the newcomer, {}, mistyped the password and was told this:\n{first}\nFrom then on {} has \
         the name {has:?} here, and with the right password the newcomer is told this:\n{}",
        scene.did, scene.stays, last.said
    );
}

/// The newcomer mistypes the password in a first run that is run once more.
#[test]
fn nor_is_the_newcomer_given_a_command_that_lets_somebody_else_back_in() {
    let scene = two("r37-first");
    scene.other.twist(|_| Some(refused()));
    let said = scene.copy().stopped(&["Invalid identifier or password"]);
    let line = format!("solarpds activate here.db {}", scene.stays);
    assert!(!said.contains(&line), "{said}");
}

/// The newcomer had an account here once, by the name that they have now, and has turned
/// it off. It is not to be public again because the old server is silent for an hour.
#[test]
fn an_older_account_of_the_newcomers_own_stays_off() {
    let scene = Scene::coming("r37-older");
    let older = make_account(
        &scene.dir,
        "here.db",
        "mover.test",
        "here.test",
        &scene.directory,
    );
    let line = format!("solarpds deactivate here.db {older}");
    pasted(&scene.dir, &line).done();
    scene.copy().done();
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    let said = scene.finish().stopped(&["502"]);
    assert_eq!(
        active(&scene.here(), &older),
        Some(false),
        "the newcomer, {}, ran the second run and was told this of the older one:\n{said}",
        scene.did
    );
}
