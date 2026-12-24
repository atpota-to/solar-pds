//! Somebody is on the way here, and signs in at the old server by an e-mail address, or by a
//! name that the PLC directory does not have for them any more. Whoever runs this server has
//! deactivated somebody else here, who has a rotation key of their own, and has the directory
//! say that they go by just that. Nobody has to be asked for that.
//!
//! The newcomer's identity still names the old server, and that server is silent for a while.
//! The second run is run as it was printed, with a code that is good.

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
use serde_json::json;
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};

/// The newcomer signs in by `name`, and the one who is deactivated says that this is theirs.
fn signs_in_by(name: &'static str) {
    let scene = Scene::coming(&format!("r38-by-{}", name.replace('@', "-")));
    let line = format!("solarpds deactivate here.db {}", scene.stays);
    pasted(&scene.dir, &line).done();
    // A key of their own, as `create-account --recovery-key` gives, and then the name.
    let own = SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap();
    let ours = scene.here().plc_rotation_key().unwrap();
    let publish = |state: &plc::State, key: &SigningKey| {
        let prev = plc::cid(scene.directory.log(&scene.stays).last().unwrap()).unwrap();
        let op = plc::sign(&state.operation(Some(&prev)), key).unwrap();
        scene.directory.take(&scene.stays, op);
        plc::check_log(&scene.stays, &scene.directory.log(&scene.stays)).unwrap();
    };
    let mut state = scene.directory.state(&scene.stays);
    state.rotation_keys.insert(0, own.public().to_did_key());
    publish(&state, &ours);
    state.also_known_as = vec![format!("at://{name}")];
    publish(&state, &own);

    let did = scene.did.clone();
    scene.other.twist(move |req| {
        let asked: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        (asked["identifier"] == name)
            .then(|| Reply::json(&json!({"did": did, "accessJwt": did, "refreshJwt": "refresh"})))
    });
    let mut args = scene.in_args();
    args[5] = name;
    let first = scene.run(args, &[]).done();
    let line = printed(&first, "solarpds move-in");
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    let said = pasted(&scene.dir, &line).stopped(&["502"]);
    assert_eq!(
        active(&scene.here(), &scene.stays),
        Some(false),
        "the newcomer, {}, ran this:\n{line}\nand was told this:\n{said}",
        scene.did
    );
}

#[test]
fn an_address_that_somebody_has_put_into_the_directory_lets_them_back_in_for_nobody() {
    signs_in_by("mover@example.com");
}

#[test]
fn nor_does_an_older_name_of_the_newcomers() {
    signs_in_by("mover-before.test");
}
