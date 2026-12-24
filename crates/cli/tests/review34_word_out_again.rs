//! Somebody who was taken out of a space's writers is out until they write again,
//! says `docs/spaces.md`, "moving house". Here the keeper of the space goes from one
//! server to another and back, by the real `move-in` and `move-out`, and nobody
//! writes who was taken out. Once they live at the server that the keeper leaves,
//! and once at the one that the keeper comes home to.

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
use serde_json::json;
use solarpds_space::Policy;
use solarpds_store::Store;
use solarpds_store::space::{Outcome, Owed};
use solarpds_syntax::Did;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn now() -> u64 {
    let since = std::time::UNIX_EPOCH.elapsed().unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

/// Makes a space in which anybody may write.
fn open_to_all(store: &Store, did: &str, uri: &str) {
    let who = store.account(did).unwrap().unwrap();
    let policy = json!({"$type": "com.atproto.memberspace.policy", "publicWrite": true});
    let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
    store
        .space_create(&who, space(uri), &Policy::read(&policy).unwrap(), now())
        .unwrap();
}

/// Takes somebody off a space's list of writers.
fn take_out(store: &Store, uri: &str, who: &str) {
    let hosted = store.hosted_space(space(uri)).unwrap().unwrap();
    let step = store
        .space_writer_remove(&hosted, Did::new(who).unwrap(), now())
        .unwrap();
    assert!(step.is_some(), "they were not on it");
}

/// Both servers do what they owe: each judges what is for its own store, and brings
/// the rest to the other, which takes it.
fn told(one: &Store, other: &Store) {
    for _ in 0..3 {
        for (at, elsewhere) in [(one, other), (other, one)] {
            for owed in at.space_owed(1000).unwrap() {
                let (Owed::Judge {
                    space: uri,
                    did,
                    rev,
                    data,
                    ..
                }
                | Owed::Repo {
                    space: uri,
                    did,
                    rev,
                    data,
                    ..
                }) = &owed
                else {
                    continue;
                };
                let host = match &owed {
                    Owed::Judge { .. } => at,
                    _ => elsewhere,
                };
                let hosted = host.hosted_space(space(uri)).unwrap().unwrap();
                host.space_wrote(&hosted, None, Did::new(did).unwrap(), *rev, data, now())
                    .unwrap();
                at.space_outcome(&owed, Outcome::Told, now()).unwrap();
            }
        }
    }
    assert_eq!(one.space_owed(10).unwrap(), []);
    assert_eq!(other.space_owed(10).unwrap(), []);
}

/// The keeper is at the other server. Two who live here write in the space there,
/// and the first is taken out. The keeper moves in here, where only the second is a
/// writer, and moves out again to where they came from, by `move-out` with nothing
/// left behind.
#[test]
fn who_was_taken_out_is_not_back_when_the_keeper_has_been_at_their_server() {
    let scene = Scene::coming("w-their-server");
    let own = scene.own();
    let rude = make_account(
        &scene.dir,
        "here.db",
        "rude.test",
        "here.test",
        &scene.directory,
    );
    let there = scene.other.store();
    open_to_all(&there, &scene.did, &own);
    write(&scene.here(), &rude, &own, "one", "a rude word", &[]);
    told(&scene.here(), &there);
    take_out(&there, &own, &rude);
    write(&scene.here(), &scene.stays, &own, "two", "hello", &[]);
    told(&scene.here(), &there);
    assert_eq!(writer_at(&there, &own, &rude), None);

    scene.copy().done();
    told(&scene.here(), &there);
    scene.finish().done();
    let here = scene.here();
    told(&here, &there);
    assert_eq!(active(&here, &scene.did), Some(true));
    assert_eq!(writer_at(&here, &own, &rude), None, "at the server between");
    assert!(writer_at(&here, &own, &scene.stays).is_some());
    drop(here);

    scene.leave(&[]).done();
    let there = scene.other.store();
    told(&scene.here(), &there);
    assert_eq!(active(&there, &scene.did), Some(true));
    assert!(writer_at(&there, &own, &scene.stays).is_some());
    assert_eq!(
        writer_at(&there, &own, &rude),
        None,
        "they have not written since they were taken out"
    );
}

/// The keeper is at the other server, and so is somebody who writes in the space.
/// The keeper moves in here, takes them out here, and somebody else writes. Then the
/// keeper goes home by `move-out`. The other server has the space still, as it was
/// when the keeper left. The copy that it gets knows of a later write than the one of
/// whoever was taken out. `running` is whether the other server does what it owes
/// right after it has taken the copy, while this one is the host.
fn comes_home(name: &str, running: bool) {
    let scene = Scene::coming(name);
    let own = scene.own();
    let rude = make_account(
        &scene.dir,
        "other.db",
        "rude.test",
        "other.test",
        &scene.directory,
    );
    let there = scene.other.store();
    open_to_all(&there, &scene.did, &own);
    write(&there, &rude, &own, "one", "a rude word", &[]);
    told(&scene.here(), &there);
    assert!(writer_at(&there, &own, &rude).is_some());

    scene.copy().done();
    scene.finish().done();
    let here = scene.here();
    told(&here, &there);
    assert!(writer_at(&here, &own, &rude).is_some());
    take_out(&here, &own, &rude);
    write(&here, &scene.stays, &own, "two", "hello", &[]);
    told(&here, &there);
    assert_eq!(writer_at(&here, &own, &rude), None);
    drop(here);

    let copies = Arc::new(AtomicUsize::new(0));
    let (count, other, db) = (
        copies.clone(),
        scene.other.clone(),
        scene.dir.file("here.db"),
    );
    scene.other.twist(move |req| {
        if !running || req.nsid != "com.atproto.space.importSpaceMeta" {
            return None;
        }
        let answer = other.answer(req);
        told(&Store::open_existing(&db).unwrap(), &other.store());
        count.fetch_add(1, Ordering::SeqCst);
        Some(answer)
    });
    scene.leave(&[]).done();
    assert_eq!(copies.load(Ordering::SeqCst) > 0, running);
    let there = scene.other.store();
    told(&scene.here(), &there);
    assert_eq!(active(&there, &scene.did), Some(true));
    assert!(writer_at(&there, &own, &scene.stays).is_some());
    assert_eq!(
        writer_at(&there, &own, &rude),
        None,
        "they wrote before the last write that the copy knows of, and not since"
    );
}

#[test]
fn who_was_taken_out_at_the_server_between_is_not_back_when_the_keeper_comes_home() {
    comes_home("w-between", false);
}

#[test]
fn who_was_taken_out_at_the_server_between_is_not_back_if_that_was_told_of_them_again() {
    comes_home("w-between-told", true);
}
