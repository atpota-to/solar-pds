//! Somebody leaves a space here when they move out with `--leave-space`, and the
//! server they go to has it from an earlier stay. What a neighbour here had written
//! in it is told to that server from then on. They take the neighbour out there, and
//! come home with `move-in`. The neighbour has written nothing since, and stays out.
//! That server says that they are out: in its archive of the space, or to whoever
//! follows it. If it says so nowhere, and the server here ran between the two runs, it
//! has told the other one once more, and was told that the neighbour is out. Only if it
//! was stopped as well, it knows nothing of that, and has them on the list again until
//! they are taken out here.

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

/// Makes a space in which anybody may write.
fn open_to_all(store: &Store, did: &str, uri: &str) {
    let who = store.account(did).unwrap().unwrap();
    let policy = json!({"$type": "com.atproto.memberspace.policy", "publicWrite": true});
    let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
    store
        .space_create(&who, space(uri), &Policy::read(&policy).unwrap(), now())
        .unwrap();
}

/// Does with what is owed what the server here does: it judges what is for this
/// store, and brings the rest to `other`, which takes it.
fn told(here: &Store, other: &Store) {
    for owed in here.space_owed(1000).unwrap() {
        let (uri, did, rev, data, at) = match &owed {
            Owed::Judge {
                space,
                did,
                rev,
                data,
                ..
            } => (space, did, rev, data, here),
            Owed::Repo {
                space,
                did,
                rev,
                data,
                ..
            } => (space, did, rev, data, other),
            Owed::Listener { .. } => continue,
        };
        let hosted = at.hosted_space(space(uri)).unwrap().unwrap();
        at.space_wrote(&hosted, None, Did::new(did).unwrap(), *rev, data, now())
            .unwrap();
        here.space_outcome(&owed, Outcome::Told, now()).unwrap();
    }
}

/// `running` is whether the server here runs between the two runs of `move-in`.
/// `left` is how the space stays here when they go, and `says` how the server they go to
/// says who was taken out.
fn taken_out_there(name: &str, left: &[&str], running: bool, says: Says) {
    let scene = Scene::going(name);
    scene.other.says(says);
    let own = scene.own();
    open_to_all(&scene.here(), &scene.did, &own);
    write(&scene.here(), &scene.did, &own, "mine", "welcome", &[]);
    // To the other server with the space, and home again.
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    // A neighbour writes in it, and it stays here when they go again.
    write(&scene.here(), &scene.stays, &own, "one", "a rude word", &[]);
    told(&scene.here(), &scene.here());
    let mut args: Vec<&str> = left.to_vec();
    if left == ["--leave-space"] {
        args.push(&own);
    }
    scene.leave(&args).done();
    let there = scene.other.store();
    told(&scene.here(), &there);
    assert!(
        writer_at(&there, &own, &scene.stays).is_some(),
        "the other server has not heard of the neighbour"
    );
    // There they are taken out.
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    let step = there
        .space_writer_remove(&hosted, Did::new(&scene.stays).unwrap(), now())
        .unwrap();
    assert!(step.is_some());
    assert_eq!(scene.here().space_owed(10).unwrap(), [], "nothing is owed");

    let mut said = scene.copy().done();
    if running {
        told(&scene.here(), &there);
    }
    said += &scene.finish().done();
    told(&scene.here(), &there);
    assert_eq!(writer_at(&there, &own, &scene.stays), None, "there");
    let here = scene.here();
    let back = says == Says::Nowhere && !running;
    let is_in = writer_at(&here, &own, &scene.stays).is_some();
    assert_eq!(is_in, back, "{said}");
    if !back {
        return;
    }
    // Taken out once more, they stay out.
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    let step = here
        .space_writer_remove(&hosted, Did::new(&scene.stays).unwrap(), now())
        .unwrap();
    assert!(step.is_some());
    told(&here, &there);
    assert_eq!(writer_at(&here, &own, &scene.stays), None, "once more");
}

const LEFT: &[&str] = &["--leave-space"];
const ALL_LEFT: &[&str] = &["--without-spaces"];

#[test]
fn who_was_taken_out_at_the_other_server_is_not_back_at_home() {
    taken_out_there("there-running", LEFT, true, Says::InTheArchive);
}

#[test]
fn who_was_taken_out_there_is_not_back_if_the_server_was_stopped() {
    taken_out_there("there-stopped", LEFT, false, Says::InTheArchive);
}

#[test]
fn who_was_taken_out_there_is_not_back_after_a_move_without_spaces() {
    taken_out_there("there-without", ALL_LEFT, false, Says::InTheArchive);
}

#[test]
fn who_was_taken_out_at_the_reference_is_not_back_if_the_server_was_stopped() {
    taken_out_there("ref-stopped", LEFT, false, Says::ToFollowers);
}

#[test]
fn who_was_taken_out_where_it_is_said_nowhere_is_not_back_if_the_server_ran() {
    taken_out_there("mum-running", LEFT, true, Says::Nowhere);
}

#[test]
fn who_was_taken_out_there_is_back_until_taken_out_here_if_nobody_could_know() {
    taken_out_there("mum-stopped", LEFT, false, Says::Nowhere);
}

#[test]
fn it_is_the_same_after_a_move_without_spaces() {
    taken_out_there("mum-without", ALL_LEFT, false, Says::Nowhere);
}
