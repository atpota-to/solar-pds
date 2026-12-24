//! Somebody was away when a copy of the store was made and has come home since, and the
//! copy was put back. She has a rotation key of her own, and has put the keys of her
//! identity in an order of her own since. The other server answers and knows her, and the
//! command that the first run of `move-in` prints is run as it is printed.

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

fn key(byte: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[byte; 32]).unwrap()
}

/// `keys` makes the rotation keys that she has in the end of this store's.
fn finished(name: &str, keys: impl Fn(String) -> Vec<String>) {
    let scene = Scene::going(name);
    let run = |line: &str| pasted(&scene.dir, line).done();
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let hers = key(0x61).public().to_did_key();
    scene
        .run(scene.in_args(), &["--recovery-key", &hers])
        .done();
    let last = ["--recovery-key", &hers, "--token", "12345-ABCDE"];
    scene.run(scene.in_args(), &last).done();
    let ours = scene.here().plc_rotation_key().unwrap().public();
    let mut state = scene.directory.state(&scene.did);
    state.rotation_keys = keys(ours.to_did_key());
    let log = scene.directory.log(&scene.did);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &key(0x61)).unwrap();
    scene.directory.take(&scene.did, op);
    plc::check_log(&scene.did, &scene.directory.log(&scene.did)).unwrap();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    // As a real one does, with a code that is none.
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.identity.signPlcOperation")
            .then(|| Reply::error(400, "InvalidToken", "Token is invalid"))
    });

    let first = scene.copy().stopped(&["This finishes the move"]);
    let ran = pasted(&scene.dir, &printed(&first, "solarpds move-in")).said;
    let again = scene.copy().said;
    assert_eq!(
        active(&scene.here(), &scene.did),
        Some(true),
        "the first run said:\n{first}\nand the command that it printed:\n{ran}\nand the first run \
         after that:\n{again}"
    );
}

#[test]
fn as_a_move_leaves_them() {
    finished("r37-order", |ours| {
        vec![key(0x61).public().to_did_key(), ours]
    });
}

#[test]
fn with_one_more_of_her_own_at_the_end() {
    finished("r37-behind", |ours| {
        let (one, two) = (key(0x61).public(), key(0x62).public());
        vec![one.to_did_key(), ours, two.to_did_key()]
    });
}

#[test]
fn with_none_but_her_own() {
    finished("r37-hers", |_| vec![key(0x61).public().to_did_key()]);
}
