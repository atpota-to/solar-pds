//! Word that somebody elsewhere has written, brought to this server between
//! the last look at the other one and the end of a move. Whoever brings it is
//! told that it was taken, and never says it again.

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
use review31_moving::{Scene, writer_at};
use solarpds_store::Store;
use solarpds_syntax::{Did, Tid};

/// Takes word of a write by somebody elsewhere, as `notifyRepoUpdate` does,
/// whether or not the space's authority is active. That it does is held by
/// `review31_moving_word.rs` beside the server.
fn takes_word(store: &Store, uri: &str, rev: Tid) {
    let hosted = store.hosted_space(space(uri)).unwrap().unwrap();
    let who = Did::new(FAR).unwrap();
    store
        .space_wrote(&hosted, None, who, rev, &[2; 32], now())
        .unwrap()
        .unwrap();
}

#[test]
fn word_taken_here_while_an_account_leaves_is_known_where_it_goes() {
    let scene = Scene::going("window-out");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], true);
    let rev = Tid::from_parts(now(), 0).unwrap();
    let (db, uri) = (scene.dir.file("here.db"), own.clone());
    scene.other.twist(move |req| {
        if req.nsid == "com.atproto.server.activateAccount" {
            takes_word(&Store::open_existing(&db).unwrap(), &uri, rev);
        }
        None
    });
    scene.leave(&[]).done();
    assert_eq!(
        writer_at(&scene.other.store(), &own, FAR),
        Some(rev),
        "it is not known where the space is now, and gone here"
    );
}

#[test]
fn word_taken_here_before_a_move_in_is_finished_is_kept() {
    let scene = Scene::coming("window-in");
    let own = scene.own();
    found(&scene.other.store(), &scene.did, &own, &[FAR], true);
    scene.copy().done();
    // The directory takes the operation, and its answer is lost.
    let (taken, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            taken.take(&did, solarpds_drisl::from_json(&req.body).unwrap());
        }
        (taken.log(&did).len() > 1).then(|| Reply::error(500, "Error", "ill"))
    });
    assert!(!scene.finish().ok);
    scene.directory.straight();
    // From here on everybody finds this server in the account's document.
    let rev = Tid::from_parts(now(), 0).unwrap();
    takes_word(&scene.here(), &own, rev);
    assert_eq!(writer_at(&scene.here(), &own, FAR), Some(rev));
    scene.finish().done();
    assert_eq!(
        writer_at(&scene.here(), &own, FAR),
        Some(rev),
        "finishing the move has replaced it with what the old server knew"
    );
}
