//! Somebody comes home after a year away, and something goes wrong at one of the
//! requests of either run, each in turn. The same two commands once more bring
//! everything here as it is where they come from, ask nothing, and leave the
//! account active in one place.
//!
//! Meanwhile they have written, emptied, deleted, let in and shown out where they
//! were, and nothing here: so there is nothing that could be in the way.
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
mod review32_home;
mod review32_leave;

use mover::*;
use review31_moving::Scene;
use review32_home::{TOKEN, wipe};
use review32_leave::*;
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

/// Someone who has been away for a year, with the names of the spaces that they
/// have something to do with.
fn away(name: &str) -> (Scene, Vec<String>) {
    let scene = Scene::going(name);
    let did = scene.did.as_str();
    let here = scene.here();
    let mut uris = furnish(&scene, &here);
    let (fading, emptied) = (room(did, "fading"), room(FAR, "emptied"));
    let theirs = room(&scene.stays, "theirs");
    found(&here, did, &fading, &[FAR], false);
    write(&here, did, &fading, "one", "to be deleted", &[]);
    write(&here, did, &emptied, "one", "to be deleted", &[]);
    found(&here, &scene.stays, &theirs, &[did], false);
    write(&here, &scene.stays, &theirs, "hers", "stays", &[]);
    write(&here, did, &theirs, "mine", "a line", &[]);
    drop(here);
    straight(&scene);
    scene.leave(&[]).done();

    // A year goes by there.
    let there = scene.other.store();
    let (own, far, fresh) = (scene.own(), scene.far(), room(did, "fresh"));
    let who = there.account(did).unwrap().unwrap();
    write(
        &there,
        did,
        &own,
        "two",
        "written away",
        &[b"a new picture"],
    );
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    let out = [Did::new(FAR).unwrap()];
    there.space_members_remove(&hosted, &out, now()).unwrap();
    write(&there, did, &far, "later", "written away", &[]);
    let path = format!("{NOTE}/guest");
    let gone = SpaceWrite::Delete {
        path: RepoPath::new(&path).unwrap(),
        or_nothing: false,
    };
    there
        .space_write(&who, space(&far), &[gone], now())
        .unwrap()
        .unwrap();
    let hosted = there.hosted_space(space(&fading)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
    wipe(&there, did, &emptied);
    found(&there, did, &fresh, &[&scene.stays], true);
    write(&there, did, &fresh, "new", "made away", &[]);
    write(&there, did, &theirs, "again", "a line", &[]);
    uris.extend([fading, emptied, theirs, fresh]);
    (scene, uris)
}

/// What the account has in its spaces: who is in it if it is its own, and what it
/// wrote.
fn has(store: &solarpds_store::Store, did: &str, uris: &[String]) -> BTreeMap<String, Kept> {
    let mut all = had(store, did, uris);
    for (uri, kept) in &mut all {
        if !uri.contains(did) {
            kept.0 = None;
        }
    }
    all
}

/// Once a move in is made.
const HERE: Where = Where {
    here: true,
    there: false,
    named_there: false,
};

/// Goes through the requests of one of the two runs.
fn at_each(second: bool) {
    for at in 0.. {
        for how in some_of(at) {
            let (scene, uris) = away(&format!("home-{second}-{at}-{how:?}"));
            let is = has(&scene.other.store(), &scene.did, &uris);
            let mut args = scene.in_args();
            if second {
                scene.copy().done();
                assert_eq!(has(&scene.here(), &scene.did, &uris), is);
                args.extend(TOKEN);
            }
            let meddler = Meddler::new(at, how);
            let ran = meddled(&scene, &args, &meddler, &|| ());
            let what = format!("{second}, {at}, {} {how:?}", meddler.name());
            let so = whereabouts(&scene);
            assert!(
                !(so.here && so.there) || ran.said.contains("now, and it is active here"),
                "{what}: {so:?}\n{}",
                ran.said
            );
            // Whoever is nowhere is told what to do, unless nobody is left to tell.
            let killed = matches!(how, How::KillBefore | How::KillAfter);
            assert!(
                so.here || so.named_there || killed || ran.said.contains("this same command again"),
                "{what}: {so:?}\n{}",
                ran.said
            );
            assert!(so.here || so.there || !ran.ok, "{what}:\n{}", ran.said);
            // Once more, with nothing said to it. The first run says itself if there
            // is nothing to copy any more.
            let copied = scene.copy();
            if so.named_there {
                assert!(copied.ok, "{what}:\n{}{}", ran.said, copied.said);
            }
            let done = scene.finish();
            assert!(done.ok, "{what}:\n{}{}", copied.said, done.said);
            assert_eq!(whereabouts(&scene), HERE, "{what}");
            assert_eq!(has(&scene.here(), &scene.did, &uris), is, "{what}");
            assert_eq!(has(&scene.other.store(), &scene.did, &uris), is, "{what}");
            if meddler.name().is_empty() {
                assert!(at > 3, "there was nothing to meddle with");
                return;
            }
        }
    }
}

#[test]
fn the_first_run_of_a_return_can_stop_anywhere() {
    at_each(false);
}

#[test]
fn the_second_run_of_a_return_can_stop_anywhere() {
    at_each(true);
}
