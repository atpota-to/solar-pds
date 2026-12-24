//! The copy that is put back has no key for spaces, and the identity names one that is
//! nowhere any more. The first run of `move-in` prints the command that finishes the
//! move all the same. Here she made a space at the other server while she was away, with
//! others in it and what she wrote. All of it comes, what is there stays as it is, and
//! `solarpds spaces on`, pasted as it is printed, has the identity name the key that is
//! here.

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
use rusqlite::Connection;
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};

/// Has the account be one that was made before there were spaces: no key for them is in
/// the store or in the identity.
fn from_before_spaces(scene: &Scene) {
    let db = Connection::open(scene.dir.file("here.db")).unwrap();
    db.execute("DELETE FROM account_key WHERE name = 'atproto_kem'", [])
        .unwrap();
    let mut state = scene.directory.state(&scene.did);
    state
        .verification_methods
        .retain(|(name, _)| name != "atproto_kem");
    let prev = plc::cid(scene.directory.log(&scene.did).last().unwrap()).unwrap();
    let rotation = scene.here().plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &rotation).unwrap();
    scene.directory.take(&scene.did, op);
}

#[test]
fn what_is_printed_brings_a_space_made_while_away_and_names_the_key_that_is_here() {
    let scene = Scene::going("r36-no-key");
    let run = |line: &str| pasted(&scene.dir, line).done();
    from_before_spaces(&scene);
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let (own, there) = (scene.own(), scene.other.store());
    found(&there, &scene.did, &own, &[&scene.stays, FAR], true);
    write(&there, &scene.did, &own, "one", "there", &[b"a picture"]);
    scene.copy().done();
    scene.finish().done();
    let named = || scene.directory.key(&scene.did, "atproto_kem");
    let was = named().unwrap();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");

    let first = scene
        .copy()
        .stopped(&["This finishes the move, with any word"]);
    let last = pasted(&scene.dir, &printed(&first, "solarpds move-in")).said;
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{last}");
    for store in [&here, &there] {
        assert_eq!(notes(store, &scene.did, &own), ["one"], "{last}");
        let mut both = vec![scene.stays.clone(), FAR.to_owned()];
        both.sort();
        assert_eq!(members(store, &own), Some(both), "{last}");
    }
    assert_eq!(active(&there, &scene.did), Some(false), "{last}");
    assert_eq!(named().unwrap(), was, "{last}");
    let on = run(&printed(&last, "solarpds spaces on"));
    let account = here.account(&scene.did).unwrap().unwrap();
    let held = here.kem_key(&account).unwrap().unwrap();
    let held = SigningKey::from_bytes(Curve::P256, &held).unwrap().public();
    assert_eq!(named(), Some(held.to_did_key()), "{on}");
    assert!(here.spaces_on(&account).unwrap(), "{on}");
}
