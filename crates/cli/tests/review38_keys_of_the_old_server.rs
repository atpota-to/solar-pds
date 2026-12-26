//! The old server signs the operation of a move in with its own rotation key, and is to
//! give it back. One that means harm puts a key of its own among the rotation keys, sends
//! that to the directory itself, and says that something went wrong. The identity names
//! this server then, with this store's key for the repo, so that the next run finishes the
//! move. Whoever ran the old server can take the identity at any time from then on, and
//! only somebody who is told of the key can do anything about it.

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

/// What the old server keeps a hold on the identity with.
fn theirs() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x66; 32]).unwrap()
}

/// `keys` makes the rotation keys that the old server puts there of those that it was
/// asked for.
fn told_of_it(name: &str, keys: fn(Vec<String>) -> Vec<String>) {
    let scene = Scene::coming(name);
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    let signs = scene.other.store().plc_rotation_key().unwrap();
    let mut done = false;
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.identity.signPlcOperation").then(|| {
            if std::mem::replace(&mut done, true) {
                return Reply::error(400, "InvalidToken", "Token is invalid");
            }
            let mut state = plc::state_of(&solarpds_drisl::from_json(&req.body).unwrap()).unwrap();
            state.rotation_keys = keys(state.rotation_keys);
            let prev = plc::cid(directory.log(&did).last().unwrap()).unwrap();
            let op = plc::sign(&state.operation(Some(&prev)), &signs).unwrap();
            directory.take(&did, op);
            plc::check_log(&did, &directory.log(&did)).unwrap();
            Reply::error(500, "InternalServerError", "Internal Server Error")
        })
    });
    // As each run says.
    let mut all = scene.finish().stopped(&["run move-in without --token"]);
    let first = scene.copy().stopped(&["names this server"]);
    all.push_str(&first);
    all.push_str(&pasted(&scene.dir, &printed(&first, "solarpds move-in")).said);

    let has = scene.directory.state(&scene.did).rotation_keys;
    assert!(has.contains(&theirs().public().to_did_key()));
    assert!(
        all.contains(&theirs().public().to_did_key()),
        "active here: {:?}. The rotation keys of the identity are {has:?}, this store's is {}, and \
         all that was said is this:\n{all}",
        active(&scene.here(), &scene.did),
        scene
            .here()
            .plc_rotation_key()
            .unwrap()
            .public()
            .to_did_key(),
    );
}

/// This store's key is there as well, behind theirs.
#[test]
fn a_key_of_the_old_servers_before_this_stores_is_said() {
    told_of_it("r38-before", |mut keys| {
        keys.insert(0, theirs().public().to_did_key());
        keys
    });
}

/// This server can sign nothing for the identity, and "this store's keys" are not what it
/// names.
#[test]
fn a_key_of_the_old_servers_in_the_place_of_this_stores_is_said() {
    told_of_it("r38-instead", |_| vec![theirs().public().to_did_key()]);
}

/// One that gives it back with a key that nobody asked for may mean well: a Solar PDS keeps
/// its owner's. It is not sent, and the key is said, since whoever knows it can ask for it.
#[test]
fn a_key_that_was_not_asked_for_is_said_and_the_operation_not_sent() {
    let scene = Scene::coming("r38-unasked");
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    let signs = scene.other.store().plc_rotation_key().unwrap();
    let unasked = theirs().public().to_did_key();
    let key = unasked.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.identity.signPlcOperation").then(|| {
            let mut state = plc::state_of(&solarpds_drisl::from_json(&req.body).unwrap()).unwrap();
            state.rotation_keys.insert(0, key.clone());
            let prev = plc::cid(directory.log(&did).last().unwrap()).unwrap();
            let op = plc::sign(&state.operation(Some(&prev)), &signs).unwrap();
            let (mut bytes, mut json) = (Vec::new(), Vec::new());
            assert!(op.encode(&mut bytes));
            solarpds_drisl::to_json(&bytes, &mut json).unwrap();
            let op: serde_json::Value = serde_json::from_slice(&json).unwrap();
            Reply::json(&serde_json::json!({ "operation": op }))
        })
    });
    let before = scene.directory.log(&scene.did).len();
    let said = scene.finish().stopped(&["is not sent", "--recovery-key"]);
    assert!(said.contains(&unasked), "{said}");
    assert_eq!(scene.directory.log(&scene.did).len(), before);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
}
