//! Two accounts here go by one name in the PLC directory. One belongs to a newcomer on the
//! way here from a server that is one of many behind one door. The other has long lived
//! here, and whoever runs this server has turned it off. Its owner has a rotation key of
//! their own, and has put the newcomer's name into the directory.
//!
//! The newcomer runs the second command as it was printed. The old server does not answer
//! just then, and so the newcomer does what is said, for the account that goes by her name.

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

/// Has the directory say this of the one who stays.
fn publish(scene: &Scene, state: &plc::State, key: &SigningKey) {
    let log = scene.directory.log(&scene.stays);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), key).unwrap();
    scene.directory.take(&scene.stays, op);
    plc::check_log(&scene.stays, &scene.directory.log(&scene.stays)).unwrap();
}

#[test]
fn whoever_was_turned_off_is_not_offered_to_one_who_is_on_the_way_here() {
    let scene = Scene::coming("r39-her-name");
    // The directory has the server behind the door, and she knows the door.
    assert_ne!(scene.directory.endpoint(&scene.did), scene.other.url);
    let line = format!("solarpds deactivate here.db {}", scene.stays);
    pasted(&scene.dir, &line).done();
    let ours = scene.here().plc_rotation_key().unwrap();
    let theirs = SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap();
    let mut state = scene.directory.state(&scene.stays);
    state.rotation_keys.insert(0, theirs.public().to_did_key());
    publish(&scene, &state, &ours);
    state.also_known_as = vec!["at://mover.test".to_owned()];
    publish(&scene, &state, &theirs);

    let line = printed(&scene.copy().done(), "solarpds move-in");
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    let said = pasted(&scene.dir, &line).stopped(&["502"]);
    // It says to run the same command with this, if it is the account that moves. Both go by
    // her name, and nothing says that this one has been here all the time. A mend by words
    // may be in others than these.
    let mut then = String::new();
    if said.contains(&format!(
        "run this same command again with --handle {}",
        scene.stays
    )) && !said.contains("lives here")
    {
        let line = line.replace("mover.test", &scene.stays);
        then = format!("$ {line}\n{}", pasted(&scene.dir, &line).said);
    }
    assert_eq!(
        active(&scene.here(), &scene.stays),
        Some(false),
        "the newcomer, {}, was told this:\n{said}\nand so let {} back in:\n{then}",
        scene.did,
        scene.stays
    );
}
