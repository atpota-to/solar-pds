//! Somebody who has been at the other server before goes there again, with some
//! things changed here since, and something goes wrong at one of the requests, each
//! in turn. The same command once more asks nothing, and has everything there as it
//! is here. If what was changed is taken back here before that, none of it is there
//! afterwards, or it is asked about.
//!
//! What goes wrong is another thing at each request. With `REVIEW33_ALL` set, all
//! of it is tried at every one, which takes some minutes.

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
use review32_leave::*;
use solarpds_store::Store;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::{Did, RepoPath};
use std::collections::BTreeMap;

/// All that can go wrong, one after the other.
const ILLS: [How; 6] = [
    How::KillBefore,
    How::Late,
    How::KillAfter,
    How::Ill,
    How::Lost,
    How::Expired,
];

/// Which of these are tried at a request.
fn some_of(at: usize) -> Vec<How> {
    match std::env::var_os("REVIEW33_ALL") {
        Some(_) => ILLS.to_vec(),
        None => vec![ILLS[at % ILLS.len()]],
    }
}

/// Who is let in here once the account is home again.
const NEW: &str = "did:plc:newnewnewnewnewnewnewnew";

/// Somebody who was at the other server with all that is in its spaces, and is home
/// again.
fn home_again(name: &str) -> (Scene, Vec<String>) {
    let scene = Scene::going(name);
    let uris = furnish(&scene, &scene.here());
    straight(&scene);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    (scene, uris)
}

/// Changes something in each of three spaces: in what is written, and in one of them
/// also in who is let in. That is not the one whose members are published. The server
/// that the tests have writes those into the repo as soon as it is given them, where
/// the reference waits for the repo, and what is there is then later than it was.
fn change(scene: &Scene, store: &Store) {
    let (did, bare) = (scene.did.as_str(), room(&scene.did, "bare"));
    write(
        store,
        did,
        &scene.own(),
        "two",
        "since",
        &[b"a picture more"],
    );
    write(store, did, &bare, "two", "since", &[]);
    enrol(store, &bare, &[NEW]);
    write(store, did, &scene.far(), "two", "since", &[]);
}

/// Takes all of that back, once the account is in use here again: a run that was
/// killed leaves writes held back for a while, and may have made an operation.
fn take_back(scene: &Scene, store: &Store) {
    let (did, bare) = (scene.did.as_str(), room(&scene.did, "bare"));
    let close = ["--close", "--plc", &scene.directory.url];
    scene.run(vec!["move-out", "here.db", did], &close).done();
    assert_eq!(active(store, did), Some(true));
    let hosted = store.hosted_space(space(&bare)).unwrap().unwrap();
    let out = [Did::new(NEW).unwrap()];
    store.space_members_remove(&hosted, &out, now()).unwrap();
    let who = store.account(did).unwrap().unwrap();
    let path = format!("{NOTE}/two");
    let gone = SpaceWrite::Delete {
        path: RepoPath::new(&path).unwrap(),
        or_nothing: false,
    };
    for uri in [scene.own(), bare, scene.far()] {
        store
            .space_write(&who, space(&uri), std::slice::from_ref(&gone), now())
            .unwrap()
            .unwrap();
    }
}

/// What is looked at after a run that was meddled with: the scene, the spaces, what
/// was here of them before it, and what was done to it.
type Then<'a> = dyn Fn(&Scene, &[String], &BTreeMap<String, Kept>, &str) + 'a;

/// Goes through the requests of the second move out, as many as there are, and gives
/// each scene to `then` once the run was meddled with, with what was here before that
/// and what was done to it.
fn at_each(name: &str, then: &Then<'_>) {
    for at in 0.. {
        for how in some_of(at) {
            let (scene, uris) = home_again(&format!("again-{name}-{at}-{how:?}"));
            change(&scene, &scene.here());
            let is = has(&scene.here(), &scene, &uris);
            let meddler = Meddler::new(at, how);
            let ran = meddled(&scene, &scene.out_args(), &meddler, &|| ());
            let what = format!("{at}, {} {how:?}", meddler.name());
            let so = whereabouts(&scene);
            assert!(!(so.here && so.there), "{what}: {so:?}\n{}", ran.said);
            if meddler.name().is_empty() {
                assert!(at > 3 && ran.ok, "{what}:\n{}", ran.said);
                return;
            }
            let what = format!("{what}:\n{}\n── and then:", ran.said);
            then(&scene, &uris, &is, &what);
        }
    }
}

/// What somebody has in these spaces, without who is in those that others keep.
fn has(store: &Store, scene: &Scene, uris: &[String]) -> BTreeMap<String, Kept> {
    let mut all = had(store, &scene.did, uris);
    for uri in uris.iter().filter(|uri| !uri.contains(&scene.did)) {
        all.get_mut(uri).unwrap().0 = None;
    }
    all
}

#[test]
fn a_second_move_out_ends_well_wherever_it_stops() {
    at_each("on", &|scene, uris, is, what| {
        let again = scene.leave(&[]);
        assert!(again.ok, "{what}\n{}", again.said);
        let there = scene.other.store();
        assert_eq!(active(&there, &scene.did), Some(true), "{what}");
        assert_eq!(active(&scene.here(), &scene.did), Some(false), "{what}");
        assert_eq!(&has(&there, scene, uris), is, "{what}\n{}", again.said);
    });
}

#[test]
fn what_is_taken_back_after_a_second_move_out_stopped_is_not_there_unasked() {
    at_each("back", &|scene, uris, _, what| {
        if whereabouts(scene).named_there {
            return;
        }
        take_back(scene, &scene.here());
        let is = has(&scene.here(), scene, uris);
        let again = scene.leave(&[]);
        if !again.ok {
            // Which is right where some of it had got there.
            says(
                &again.said,
                "it is not known here which of the two is the later",
            );
            return;
        }
        let there = has(&scene.other.store(), scene, uris);
        assert_eq!(there, is, "{what}\n{}", again.said);
    });
}
