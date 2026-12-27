//! What the first run of `move-in` prints to somebody whom a copy put back left active
//! nowhere is pasted as it is, with the password and any word in it, where the name of the
//! store wants quotes and a flag was given.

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
use review32_leave::pasted;

/// A name that a shell does not leave alone.
const ODD: &str = "it's $HOME & `my` store.db";

/// The arguments of `move-in` with another store.
fn in_args<'a>(scene: &'a Scene, store: &'a str) -> Vec<&'a str> {
    let mut args = scene.in_args();
    let at = args.iter().position(|arg| *arg == "here.db").unwrap();
    args[at] = store;
    args
}

/// Has the copy take the place of the store, under the name `store`.
fn put_back(scene: &Scene, store: &str) {
    let dir = &scene.dir;
    for name in ["here.db", "here.db-wal", "here.db-shm"] {
        let _ = std::fs::remove_file(dir.file(name));
    }
    std::fs::copy(dir.file("copy.db"), dir.file(store)).unwrap();
    if store != "here.db" {
        let (from, to) = (dir.file("here.db.blobs"), format!("{store}.blobs"));
        let _ = std::fs::rename(from, dir.file(&to));
    }
    Ran::of(&solarpds(dir, &["wake", store]).output().unwrap()).done();
}

/// A copy of the store.
fn put_by(scene: &Scene) {
    pasted(
        &scene.dir,
        "solarpds wind-down here.db && cp here.db copy.db && solarpds wake here.db",
    )
    .done();
}

#[test]
fn a_store_whose_name_wants_quotes() {
    let scene = Scene::going("r35-line-odd");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(
        &scene.here(),
        &scene.did,
        &own,
        "one",
        "before",
        &[b"a picture"],
    );
    scene.leave(&[]).done();
    put_by(&scene);
    write(&scene.other.store(), &scene.did, &own, "two", "there", &[]);
    scene.copy().done();
    scene.finish().done();
    put_back(&scene, ODD);
    let store = || solarpds_store::Store::open(&scene.dir.file(ODD)).unwrap();
    assert_eq!(active(&store(), &scene.did), Some(false));
    let said = scene
        .run(in_args(&scene, ODD), &["--leave-missing-blobs"])
        .stopped(&["This finishes the move"]);
    let line = whole(&said);
    assert!(line.contains("--leave-missing-blobs"), "{line}");
    pasted(&scene.dir, &line).done();
    assert_eq!(active(&store(), &scene.did), Some(true));
    assert_eq!(notes(&store(), &scene.did, &own), ["one", "two"]);
}

/// The command as it is printed, with a word for the code.
fn whole(said: &str) -> String {
    let line = said
        .lines()
        .find(|line| line.trim().starts_with("solarpds move-in"));
    let line = line.unwrap().trim();
    line.replace("<code>", "x")
}
