//! What the program says at the end of a run of `move-in` or `move-out`, held
//! against what comes of doing what it says.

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
use serde_json::Value as Json;
use solarpds_repo::{Curve, SigningKey};
use std::sync::atomic::{AtomicBool, Ordering};

/// What a server says that is ill.
fn ill() -> Reply {
    Reply::error(500, "InternalServerError", "Internal Server Error")
}

#[test]
fn the_second_run_as_it_is_printed_names_the_recovery_key_of_the_first() {
    let scene = Scene::coming("recovery");
    let key = SigningKey::from_bytes(Curve::K256, &[0x44; 32]).unwrap();
    let key = key.public().to_did_key();
    let said = scene.run(scene.in_args(), &["--recovery-key", &key]).done();
    // What is printed is run as it is, with the two gaps filled.
    let line = said
        .lines()
        .find(|line| line.trim_start().starts_with("solarpds move-in"))
        .unwrap();
    let line = line
        .replace("<password>", "the-password")
        .replace("<code>", "12345-ABCDE");
    let mut args: Vec<&str> = line.split_whitespace().skip(1).collect();
    args.extend(["--plc", &scene.directory.url]);
    scene.run(args, &[]).done();
    let keys = scene.directory.state(&scene.did).rotation_keys;
    assert!(
        keys.contains(&key),
        "the operation is made for good, without the recovery key: {keys:?}"
    );
}

#[test]
fn an_account_that_a_run_leaves_deactivated_is_said_to_be_so() {
    let scene = Scene::going("still-off");
    // As a run leaves it that was killed. Its own words may be long gone.
    scene.here().deactivate(&scene.did, now()).unwrap();
    scene
        .other
        .twist(|req| (req.nsid == "com.atproto.repo.importRepo").then(ill));
    let ran = scene.leave(&[]);
    assert!(!ran.ok);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert!(
        ran.said.contains("solarpds activate"),
        "it takes no writes, and all that is said is: {}",
        ran.said
    );
}

#[test]
fn an_account_that_is_deactivated_is_not_said_to_be_as_it_was() {
    let scene = Scene::going("as-it-was");
    found(&scene.here(), &scene.did, &scene.own(), &[], true);
    scene.here().deactivate(&scene.did, now()).unwrap();
    scene
        .other
        .before_spaces(&Reply::error(501, "MethodNotImplemented", ""));
    let ran = scene.leave(&[]);
    assert!(!ran.ok);
    assert!(
        ran.said.contains("solarpds activate"),
        "it takes no writes, and all that is said is: {}",
        ran.said
    );
}

#[test]
fn a_move_to_a_server_that_goes_by_another_address_is_finished_as_is_said() {
    // One that answers at one address for many, and names the one that the
    // account is to be found at.
    let scene = Scene::going("address");
    found(&scene.here(), &scene.did, &scene.own(), &[], true);
    let (other, first) = (scene.other.clone(), AtomicBool::new(true));
    scene.other.twist(move |req| match req.nsid.as_str() {
        "com.atproto.identity.getRecommendedDidCredentials" => {
            let mut reply = other.answer(req);
            let mut says: Json = serde_json::from_slice(&reply.body).unwrap();
            says["services"]["atproto_pds"]["endpoint"] = "https://one-of-many.other.test".into();
            reply.body = says.to_string().into_bytes();
            Some(reply)
        }
        "com.atproto.server.activateAccount" => first.swap(false, Ordering::SeqCst).then(ill),
        _ => None,
    });
    scene
        .leave(&[])
        .stopped(&["is not active yet", "run this same command again"]);
    let ran = scene.leave(&[]);
    says(
        &ran.said,
        &format!("https://one-of-many.other.test (at {})", scene.other.url),
    );
    assert!(
        ran.ok,
        "active at neither server, and the same command run again says: {}",
        ran.said
    );
}

#[test]
fn a_move_whose_old_server_will_not_let_go_is_said_to_be_done() {
    let scene = Scene::coming("let-go");
    scene.copy().done();
    scene
        .other
        .twist(|req| (req.nsid == "com.atproto.server.deactivateAccount").then(ill));
    let ran = scene.finish();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
    scene.other.straight();
    let again = scene.finish();
    assert!(
        ran.said.contains("has moved here") || again.said.contains("has moved here"),
        "it has moved, and is active at the old server too. What is said is first:\n{}\nand \
         then:\n{}",
        ran.said,
        again.said
    );
}
