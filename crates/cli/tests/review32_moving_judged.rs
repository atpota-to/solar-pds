//! What the judge of the second review of moving adds: what the mends must leave
//! as it is, and one more way in which a move in is held for ever.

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
use serde_json::{Value as Json, json};
use solarpds_repo::{Curve, SigningKey, plc};
use solarpds_syntax::Tid;

/// Nothing is left over from before that anybody would have to be asked about:
/// all that is written is written where the account is active, and goes along each
/// time, in a space of its own and in somebody else's.
#[test]
fn going_and_coming_with_a_word_at_each_end_asks_nothing() {
    let scene = Scene::going("to-and-fro");
    let (own, far) = (scene.own(), scene.far());
    found(&scene.here(), &scene.did, &own, &[FAR], true);
    let mut all = Vec::new();
    let mut write_all = |store: &solarpds_store::Store, key: String| {
        for uri in [&own, &far] {
            write(store, &scene.did, uri, &key, "a word", &[]);
        }
        all.push(key);
        for uri in [&own, &far] {
            assert_eq!(notes(store, &scene.did, uri), all, "in {uri}");
        }
    };
    for round in 0..3 {
        write_all(&scene.here(), format!("n{round}-here"));
        scene.leave(&[]).done();
        write_all(&scene.other.store(), format!("n{round}-there"));
        scene.copy().done();
        scene.finish().done();
    }
    write_all(&scene.here(), "n9-home".to_owned());
    enrol(&scene.here(), &own, &[&scene.stays]);
    scene.leave(&[]).done();
    write_all(&scene.other.store(), "n9-there".to_owned());
    let who = members(&scene.other.store(), &own).unwrap();
    assert!(who.contains(&FAR.to_owned()) && who.contains(&scene.stays));
}

/// The reference server gives a repo that it takes in a revision of its own, and
/// keeps the commit in it as it came: until the account writes there, what
/// `getLatestCommit` says is not the revision that the commit has. The CID of the
/// commit is the same in both.
#[test]
fn a_repo_whose_revision_there_is_not_that_of_its_commit_can_come_here() {
    let scene = Scene::coming("two-revisions");
    let other = scene.other.clone();
    let rev = Tid::from_parts(now(), 7).unwrap().to_string();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.sync.getLatestCommit").then(|| {
            let mut said: Json = serde_json::from_slice(&other.answer(req).body).unwrap();
            said["rev"] = json!(rev);
            Reply::json(&said)
        })
    });
    scene.copy().done();
    let ran = scene.finish();
    assert_eq!(
        active(&scene.here(), &scene.did),
        Some(true),
        "nobody has written there since, and the last run says so each time:\n{}",
        ran.said
    );
}

/// A commit stays signed with the key that the identity named when it was made,
/// where the server does not sign it anew: it is taken in as long as the identity
/// has named that key at all.
#[test]
fn a_repo_that_is_signed_with_a_key_the_identity_named_before_can_come_here() {
    let scene = Scene::coming("signed-before");
    let there = scene.other.store();
    let key = SigningKey::from_bytes(Curve::K256, &[0x51; 32]).unwrap();
    // It has a new key there, and has written nothing since.
    there.set_signing_key(&scene.did, &key).unwrap();
    let log = scene.directory.log(&scene.did);
    let state = scene
        .directory
        .state(&scene.did)
        .with_method("atproto", &key.public());
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(
        &state.operation(Some(&prev)),
        &there.plc_rotation_key().unwrap(),
    );
    scene.directory.take(&scene.did, op.unwrap());
    scene.copy().done();
    scene.finish().done();
    let here = scene.here();
    let who = here.account(&scene.did).unwrap().unwrap();
    let was = there.account(&scene.did).unwrap().unwrap();
    assert_eq!(who.data, was.data);
    assert!(who.rev > was.rev, "it is signed here by now");
}
