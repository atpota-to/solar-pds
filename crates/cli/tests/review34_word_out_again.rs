//! Somebody who was taken out of a space's writers at one server is one again at
//! the next, without having written since, in two ways that `docs/spaces.md` names
//! under "moving house". Here the keeper of the space goes from one server to
//! another and back, by the real `move-in` and `move-out`, and nobody writes who was
//! taken out. Once they live at the server that the keeper leaves, which was never
//! told that they were taken out elsewhere, and once at the one that the keeper
//! comes home to, which judges again whom it had in the space before.
//!
//! What that comes to is held here: they are in only where they could be by writing
//! again, taken out once more they stay out, and where the rule does not let them
//! write any more they are out all the time.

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
use solarpds_space::{Member, Policy};
use solarpds_store::Store;
use solarpds_store::space::{Outcome, Owed, SpaceError};
use solarpds_syntax::Did;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn now() -> u64 {
    let since = std::time::UNIX_EPOCH.elapsed().unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

/// The rule that members may write, and everybody else or not.
fn rule(everybody: bool) -> Policy {
    let policy = json!({"$type": "com.atproto.memberspace.policy", "publicWrite": everybody});
    let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
    Policy::read(&policy).unwrap()
}

/// Makes a space in which anybody may write.
fn open_to_all(store: &Store, did: &str, uri: &str) {
    let who = store.account(did).unwrap().unwrap();
    store
        .space_create(&who, space(uri), &rule(true), now())
        .unwrap();
}

/// Has nobody but this one write in it from now on.
fn only(store: &Store, uri: &str, who: &str) {
    let hosted = store.hosted_space(space(uri)).unwrap().unwrap();
    let may = Member {
        read: true,
        write: true,
    };
    store
        .space_members_put(&hosted, &[(Did::new(who).unwrap(), may)], now())
        .unwrap();
    store.space_update(&hosted, &rule(false), now()).unwrap();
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
                let who = Did::new(did).unwrap();
                let outcome = match host.space_wrote(&hosted, None, who, *rev, data, now()) {
                    Err(SpaceError::MayNotWrite) => Outcome::Refused,
                    taken => {
                        taken.unwrap();
                        Outcome::Told
                    }
                };
                at.space_outcome(&owed, outcome, now()).unwrap();
            }
        }
    }
    assert_eq!(one.space_owed(10).unwrap(), []);
    assert_eq!(other.space_owed(10).unwrap(), []);
}

/// Where somebody stands at the end who was taken out and has not written since:
/// back if they `may` write, and then out for good once they are taken out there.
fn back_if(may: bool, host: &Store, other: &Store, uri: &str, who: &str) {
    let last = |store: &Store| {
        let whose = store.account(who).unwrap()?;
        let head = store.space_head(&whose, space(uri)).unwrap().unwrap();
        Some(head.rev)
    };
    let wrote = last(host).or_else(|| last(other));
    assert_eq!(writer_at(host, uri, who), wrote.filter(|_| may));
    if may {
        take_out(host, uri, who);
        told(host, other);
        assert_eq!(writer_at(host, uri, who), None, "taken out once more");
    }
}

/// The keeper is at the other server. Two who live here write in the space there,
/// and the first is taken out. The keeper moves in here, where only the second is a
/// writer, and moves out again to where they came from, by `move-out` with nothing
/// left behind. That server is told of whoever wrote here, since this one was never
/// told that somebody was taken out there.
fn been_at_their_server(name: &str, may: bool) {
    let scene = Scene::coming(name);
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
    if !may {
        only(&there, &own, &scene.stays);
    }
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
    back_if(may, &there, &scene.here(), &own, &rude);
}

#[test]
fn who_was_taken_out_elsewhere_is_back_when_the_keeper_leaves_their_server_by_move_out() {
    been_at_their_server("w-their-server", true);
}

#[test]
fn who_was_taken_out_and_may_not_write_is_not_back_when_the_keeper_leaves_their_server() {
    been_at_their_server("w-their-server-not", false);
}

/// The keeper is at the other server, and so is somebody who writes in the space.
/// The keeper moves in here, takes them out here, and somebody else writes. Then the
/// keeper goes home by `move-out`. The other server has the space still, as it was
/// when the keeper left, and is not told when the copy was asked for: it judges
/// everybody again who was in the space then. `running` is whether it does what it
/// owes right after it has taken the copy, while this one is the host.
fn comes_home(name: &str, may: bool, running: bool) {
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
    if !may {
        only(&here, &own, &scene.stays);
    }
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
    back_if(may, &there, &scene.here(), &own, &rude);
}

#[test]
fn who_was_taken_out_at_the_server_between_is_back_when_the_keeper_comes_home_by_move_out() {
    comes_home("w-between", true, false);
}

#[test]
fn it_is_the_same_if_the_server_between_was_told_of_them_again() {
    comes_home("w-between-told", true, true);
}

#[test]
fn who_was_taken_out_and_may_not_write_is_not_back_when_the_keeper_comes_home() {
    comes_home("w-between-not", false, false);
}
