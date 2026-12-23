//! What the tests of the second review of moving in and coming home share: a
//! third server, and a tool that is not this program moving somebody to it.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::mover::*;
use crate::review31_moving::Scene;
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::space::SpaceWrite;
use solarpds_store::{ImportOptions, Store};
use solarpds_syntax::RepoPath;

/// The method a server is asked for its list with.
pub const LIST: &str = "com.atproto.space.listSpaces";
/// The method that has the old server email a code.
pub const CODE: &str = "com.atproto.identity.requestPlcOperationSignature";
/// The code, as it is given to the second run.
pub const TOKEN: [&str; 2] = ["--token", "12345-ABCDE"];

/// A third server.
pub fn third(scene: &Scene, name: &str) -> Pds {
    Pds::start(&scene.dir, name, &scene.directory)
}

/// Moves the account from one server to another with a tool that takes the
/// public repo along and knows nothing of spaces. Afterwards it is active at
/// the second and not at the first.
pub fn moved_by_another_tool(scene: &Scene, from: &Pds, to: &Pds) {
    let did = scene.did.as_str();
    let (old, mut new) = (from.store(), to.store());
    let mut car = Vec::new();
    old.export_repo(did, &mut car).unwrap();
    let options = ImportOptions {
        expect_did: Some(did),
        deactivated: true,
        ..ImportOptions::default()
    };
    if new.account(did).unwrap().is_some() {
        new.replace_repo(&mut &car[..], &options).unwrap();
    } else {
        new.import_repo(&mut &car[..], &options).unwrap();
        let key = SigningKey::from_bytes(Curve::K256, &[0x42; 32]).unwrap();
        new.set_signing_key(did, &key).unwrap();
        let who = new.account(did).unwrap().unwrap();
        new.set_kem_key(&who, &[0x43; 32]).unwrap();
    }
    let who = new.account(did).unwrap().unwrap();
    let signing = new.signing_key_public(&who).unwrap().unwrap();
    let kem = SigningKey::from_bytes(Curve::P256, &new.kem_key(&who).unwrap().unwrap())
        .unwrap()
        .public();
    let state = plc::State::new(
        vec![new.plc_rotation_key().unwrap().public().to_did_key()],
        &signing,
        "mover.test",
        &to.url,
    )
    .with_method("atproto_kem", &kem);
    let log = scene.directory.log(did);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(
        &state.operation(Some(&prev)),
        &old.plc_rotation_key().unwrap(),
    )
    .unwrap();
    scene.directory.take(did, op);
    let mut doc = Vec::new();
    assert!(plc::document(did, &scene.directory.state(did)).encode(&mut doc));
    new.set_identity(did, Some("mover.test"), &doc, now())
        .unwrap();
    new.activate(did, now()).unwrap();
    old.deactivate(did, now()).unwrap();
}

/// What `move-in` is given when it is from this server.
pub fn in_from<'a>(scene: &'a Scene, from: &'a Pds) -> Vec<&'a str> {
    scene
        .in_args()
        .into_iter()
        .map(|word| {
            if word == scene.other.url {
                from.url.as_str()
            } else {
                word
            }
        })
        .collect()
}

/// Deletes all that somebody wrote in a space.
pub fn wipe(store: &Store, did: &str, uri: &str) {
    let who = store.account(did).unwrap().unwrap();
    let paths: Vec<String> = notes(store, did, uri)
        .iter()
        .map(|key| format!("{NOTE}/{key}"))
        .collect();
    let writes: Vec<SpaceWrite<'_>> = paths
        .iter()
        .map(|path| SpaceWrite::Delete {
            path: RepoPath::new(path).unwrap(),
            or_nothing: false,
        })
        .collect();
    store
        .space_write(&who, space(uri), &writes, now())
        .unwrap()
        .unwrap();
}
