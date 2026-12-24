//! The old server puts a rotation key of its own into the operation of a move in, sends that
//! to the directory itself and says that something went wrong, as in
//! `review38_keys_of_the_old_server.rs`. Then it does not let the account in any more, which
//! is its own to say. What is printed leads to `solarpds activate` then, and ends well.
//!
//! Whoever ran the old server can take the identity at any time from then on, and only
//! somebody who is told of the key can do anything about it.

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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn a_key_of_the_old_servers_is_said_also_where_that_lets_nobody_in() {
    let scene = Scene::coming("r39-keys-refused");
    let theirs = SigningKey::from_bytes(Curve::K256, &[0x66; 32])
        .unwrap()
        .public()
        .to_did_key();
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    let signs = scene.other.store().plc_rotation_key().unwrap();
    let (key, sent) = (theirs.clone(), Arc::new(AtomicBool::new(false)));
    scene.other.twist(move |req| match req.nsid.as_str() {
        "com.atproto.identity.signPlcOperation" => {
            let mut state = plc::state_of(&solarpds_drisl::from_json(&req.body).unwrap()).unwrap();
            state.rotation_keys.insert(0, key.clone());
            let prev = plc::cid(directory.log(&did).last().unwrap()).unwrap();
            let op = plc::sign(&state.operation(Some(&prev)), &signs).unwrap();
            directory.take(&did, op);
            plc::check_log(&did, &directory.log(&did)).unwrap();
            sent.store(true, Ordering::SeqCst);
            Some(Reply::error(
                500,
                "InternalServerError",
                "Internal Server Error",
            ))
        }
        "com.atproto.server.createSession" if sent.load(Ordering::SeqCst) => {
            let words = "Invalid identifier or password";
            Some(Reply::error(401, "AuthenticationRequired", words))
        }
        _ => None,
    });
    // As each run says, or the same second run once more where the first says nothing.
    let mut all = scene.finish().stopped(&["run move-in without --token"]);
    let first = scene.copy().said;
    all += &first;
    if !first.contains("solarpds ") {
        let by_did = scene.run(scene.did_args(), &[]).said;
        all += &by_did;
    }
    all += &if all.contains("solarpds move-in") {
        pasted(&scene.dir, &printed(&all, "solarpds move-in")).said
    } else {
        scene.finish().said
    };
    all += &pasted(&scene.dir, &printed(&all, "solarpds activate")).done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{all}");
    let has = scene.directory.state(&scene.did).rotation_keys;
    assert!(has.contains(&theirs), "{has:?}");
    assert!(
        all.contains(&theirs),
        "active here. The rotation keys of the identity are {has:?}, of which the first is the old \
         server's, and all that was said is this:\n{all}"
    );
}
