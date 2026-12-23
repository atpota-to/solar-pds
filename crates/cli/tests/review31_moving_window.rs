//! Word that somebody elsewhere has written, brought to this server between
//! the last look at the other one and the end of a move. Whoever is told that
//! it was taken never says it again, so it may be taken only where the space
//! then is. In that time the account is not active here, and the server sends
//! whoever brings word away until later.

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

/// Brings word of a write by somebody elsewhere, and says whether it was
/// taken. As in the server, which looks right before it writes the word down,
/// that is so only while the space's authority is active here. That the
/// server does so is held by `review31_moving_word.rs` beside it.
fn takes_word(store: &Store, did: &str, uri: &str, rev: Tid) -> bool {
    let account = store.account(did).unwrap().unwrap();
    if store.account_status(&account).unwrap().is_some() {
        return false;
    }
    let hosted = store.hosted_space(space(uri)).unwrap().unwrap();
    let who = Did::new(FAR).unwrap();
    store
        .space_wrote(&hosted, None, who, rev, &[2; 32], now())
        .unwrap()
        .unwrap();
    true
}

#[test]
fn word_taken_here_while_an_account_leaves_is_known_where_it_goes() {
    let scene = Scene::going("window-out");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], true);
    let rev = Tid::from_parts(now(), 0).unwrap();
    let (db, uri) = (scene.dir.file("here.db"), own.clone());
    let did = scene.did.clone();
    let (said, taken) = std::sync::mpsc::channel();
    scene.other.twist(move |req| {
        if req.nsid == "com.atproto.server.activateAccount" {
            let here = Store::open_existing(&db).unwrap();
            said.send(takes_word(&here, &did, &uri, rev)).unwrap();
        }
        None
    });
    scene.leave(&[]).done();
    let taken: Vec<bool> = taken.try_iter().collect();
    assert_eq!(
        taken,
        [false],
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
    assert!(
        !takes_word(&scene.here(), &scene.did, &own, rev),
        "finishing the move would replace it with what the old server knew"
    );
    scene.finish().done();
    // They come again, as they were told to.
    assert!(takes_word(&scene.here(), &scene.did, &own, rev));
    assert_eq!(writer_at(&scene.here(), &own, FAR), Some(rev));
}
