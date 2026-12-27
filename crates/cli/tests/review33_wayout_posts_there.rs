//! Going back to a server that never heard that the account had left: it is
//! active there still, and an app has gone on posting. `move-out` says that it
//! is deactivated there, and sends the public repo from here over it.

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
use solarpds_store::{ImportOptions, Store};

/// Writes a public post into a store, as an app does at that server.
fn post(scene: &Scene, db: &str, key: &str) {
    std::fs::write(
        scene.dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"a","createdAt":"2026-12-24T01:00:00.000Z"}"#,
    )
    .unwrap();
    let words = [
        "write",
        db,
        &scene.did,
        "create",
        "app.bsky.feed.post",
        key,
        "post.json",
    ];
    Ran::of(&solarpds(&scene.dir, &words).output().unwrap()).done();
}

/// Whether a public post is in a store.
fn has(scene: &Scene, db: &str, key: &str) -> bool {
    let words = ["record", db, &scene.did, "app.bsky.feed.post", key];
    solarpds(&scene.dir, &words)
        .output()
        .unwrap()
        .status
        .success()
}

/// The reference takes a repo in place of the one of an account that is active,
/// where the server the tests have does so only of one that is not.
fn takes_a_repo_as_the_reference_does(scene: &Scene) {
    let db = scene.other.db.clone();
    scene.other.twist(move |req| {
        if req.nsid != "com.atproto.repo.importRepo" {
            return None;
        }
        let mut store = Store::open(&db).unwrap();
        let was = active(&store, &req.who);
        store.deactivate(&req.who, now()).unwrap();
        let options = ImportOptions {
            expect_did: Some(&req.who),
            deactivated: true,
            ..ImportOptions::default()
        };
        store.replace_repo(&mut &req.body[..], &options).unwrap();
        if was == Some(true) {
            store.activate(&req.who, now()).unwrap();
        }
        Some(Reply::nothing())
    });
}

#[test]
fn what_was_posted_at_the_new_server_and_is_nowhere_else_is_not_replaced_without_a_word() {
    let scene = Scene::going("posts-there");
    scene.leave(&[]).done();
    post(&scene, "other.db", "first");
    scene.copy().done();
    // The other server goes down just before it would hear that the account has left.
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.server.deactivateAccount")
            .then(|| Reply::error(503, "ServiceUnavailable", "down"))
    });
    scene
        .finish()
        .stopped(&["has moved here all the same", "One thing is left"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
    // It is back, and so is the app that was signed in there.
    takes_a_repo_as_the_reference_does(&scene);
    post(&scene, "other.db", "second");
    assert!(has(&scene, "here.db", "first") && !has(&scene, "here.db", "second"));

    let ran = scene.leave(&[]);
    assert!(
        has(&scene, "other.db", "second"),
        "the post was there alone, and is nowhere now. The run {}, and said:\n{}",
        if ran.ok { "went through" } else { "stopped" },
        ran.said
    );
}
