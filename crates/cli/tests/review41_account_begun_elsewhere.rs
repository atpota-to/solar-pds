//! Second review of a DID that is begun here, at 4ff460e, where its account comes from
//! another server: somebody with a recovery key took the DID there before it was finished
//! here, and moves it back later.
//!
//! `import` and `move-in` refuse it as long as it is begun, since the account would sign
//! with another key than the one that was made for it. This holds, and is kept for what
//! comes with that: nothing is changed by it at either server, and no code is asked for that
//! would be spent for nothing; the words name the way on; and once it is given up both go
//! through.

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

use review31_moving::Scene;
use review32_leave::whereabouts;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Begun;

const CODE: &str = "com.atproto.identity.requestPlcOperationSignature";

/// Has the one who moves begun here as well.
fn begin(scene: &Scene) {
    let begun = Begun {
        did: scene.did.clone(),
        handle: "mover.test".to_owned(),
        hostname: "here.test".to_owned(),
        directory: scene.directory.url.clone(),
        operation: vec![0xa0],
        signing: SigningKey::from_bytes(Curve::K256, &[9; 32]).unwrap(),
        kem: [9; 32],
    };
    assert!(scene.here().begin_account(&begun).unwrap().is_none());
}

/// Gives it up by the command that was said.
fn give_up(scene: &Scene, said: &str) {
    let way = format!("create-account <store> --forget {}", scene.did);
    assert!(said.contains(&way), "{said}");
    let args = vec!["create-account", "here.db", "--forget", &scene.did];
    scene.run(args, &[]).done();
}

#[test]
fn a_move_in_changes_nothing_until_it_is_given_up() {
    let scene = Scene::coming("r41-begun-move");
    begin(&scene);
    let said = scene.copy().stopped(&["was begun here", &scene.did]);
    assert_eq!(scene.other.asked(CODE), 0, "{said}");
    assert!(scene.here().account(&scene.did).unwrap().is_none());
    assert!(whereabouts(&scene).there, "{said}");
    assert_eq!(scene.here().begun_accounts().unwrap().len(), 1);

    give_up(&scene, &said);
    scene.copy().done();
    assert_eq!(scene.other.asked(CODE), 1);
    scene.finish().done();
    let so = whereabouts(&scene);
    assert!(so.here && !so.there && !so.named_there, "{so:?}");
}

#[test]
fn an_import_changes_nothing_until_it_is_given_up() {
    let scene = Scene::coming("r41-begun-import");
    let export = vec!["export", "other.db", &scene.did, "it.car"];
    scene.run(export, &[]).done();
    begin(&scene);
    let import = || scene.run(vec!["import", "here.db", "it.car"], &[]);
    let said = import().stopped(&["was begun here", &scene.did]);
    assert!(scene.here().account(&scene.did).unwrap().is_none());
    assert_eq!(scene.here().begun_accounts().unwrap().len(), 1);

    give_up(&scene, &said);
    import().done();
    assert!(scene.here().account(&scene.did).unwrap().is_some());
}
