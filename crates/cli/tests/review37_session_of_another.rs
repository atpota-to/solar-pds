//! The command that the first run of `move-in` prints names a DID to sign in by and has the
//! rotation keys of that identity. The second run signs in with it and goes on with the
//! account that the old server says the session is for, whichever that is.
//!
//! Somebody has left this server, runs the one that a newcomer comes from, and has a
//! rotation key of their own. With that they have the directory say that they are here
//! again and go by the newcomer's name: their move is one that is not finished. The
//! newcomer has a code, and runs the first half once more, as it says to for a picture that
//! did not come.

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
use solarpds_repo::{Curve, SigningKey};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The key that whoever runs the old server keeps.
fn their_key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap()
}

/// Has the directory say this of a DID.
fn publish(scene: &Scene, did: &str, state: &plc::State, key: &SigningKey) {
    let log = scene.directory.log(did);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), key).unwrap();
    scene.directory.take(did, op);
    plc::check_log(did, &scene.directory.log(did)).unwrap();
}

/// The one of the scene has left and says that they are `newcomer.test` and here again.
/// Gives the newcomer, whose account is at `third` and copied here already.
fn two(name: &str) -> (Scene, Pds, String) {
    let scene = Scene::going(name);
    let ours = scene.here().plc_rotation_key().unwrap();
    let mut state = scene.directory.state(&scene.did);
    state
        .rotation_keys
        .insert(0, their_key().public().to_did_key());
    publish(&scene, &scene.did, &state, &ours);
    scene.leave(&[]).done();
    state.also_known_as = vec!["at://newcomer.test".to_owned()];
    publish(&scene, &scene.did, &state, &their_key());

    let third = Pds::start(&scene.dir, "third", &scene.directory);
    let newcomer = make_account(
        &scene.dir,
        "third.db",
        "newcomer.test",
        "third.test",
        &scene.directory,
    );
    first_run(&scene, &third).done();
    (scene, third, newcomer)
}

/// The newcomer's first run.
fn first_run(scene: &Scene, third: &Pds) -> Ran {
    let mut args = scene.in_args();
    args[3] = &third.url;
    args[5] = "newcomer.test";
    scene.run(args, &[])
}

fn session(did: &str) -> Reply {
    Reply::json(&serde_json::json!({
        "did": did, "handle": "newcomer.test", "accessJwt": did, "refreshJwt": "refresh",
    }))
}

/// What is printed is run, with the right password and the code.
#[track_caller]
fn nobody_elses_key(scene: &Scene, newcomer: &str, said: &str) {
    let mut ran = String::new();
    if said.contains("solarpds move-in") {
        ran = pasted(&scene.dir, &printed(said, "solarpds move-in")).said;
    }
    let keys = scene.directory.state(newcomer).rotation_keys;
    assert!(
        !keys.contains(&their_key().public().to_did_key()),
        "the newcomer, {newcomer}, was told this:\n{said}\nand that command said:\n{ran}\nThe \
         newcomer's identity has these rotation keys from then on, of which the first is that of \
         {}: {keys:?}",
        scene.did
    );
}

/// The old server refuses the name, and says yes to the DID that is in the command.
#[test]
fn a_session_for_another_account_than_the_did_that_was_given_is_not_gone_on_with() {
    let (scene, third, newcomer) = two("r37-session");
    let who = newcomer.clone();
    third.twist(move |req| {
        (req.nsid == "com.atproto.server.createSession").then(|| {
            let asked: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            match asked["identifier"].as_str().unwrap() {
                "newcomer.test" => {
                    let words = "Invalid identifier or password";
                    Reply::error(401, "AuthenticationRequired", words)
                }
                _ => session(&who),
            }
        })
    });
    let said = first_run(&scene, &third).stopped(&["Invalid identifier or password"]);
    nobody_elses_key(&scene, &newcomer, &said);
}

/// The old server says that the newcomer's name is that of the other account, once.
#[test]
fn nor_one_that_the_name_was_said_to_be_of_a_moment_ago() {
    let (scene, third, newcomer) = two("r37-once");
    let (who, other) = (newcomer.clone(), scene.did.clone());
    let asked = AtomicUsize::new(0);
    third.twist(move |req| {
        (req.nsid == "com.atproto.server.createSession").then(|| {
            match asked.fetch_add(1, Ordering::SeqCst) {
                0 => session(&other),
                _ => session(&who),
            }
        })
    });
    let said = first_run(&scene, &third).said;
    nobody_elses_key(&scene, &newcomer, &said);
}
