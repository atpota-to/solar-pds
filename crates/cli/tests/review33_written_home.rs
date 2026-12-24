//! `move-in` by the real program, and who is on a space's list of writers after
//! it: somebody who was taken out before the copy, somebody who writes between
//! the last look at the old server and the end of the move, and both if the
//! program is killed in between.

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
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

const META: &str = "com.atproto.space.exportSpaceMeta";
const TOKEN: [&str; 2] = ["--token", "12345-ABCDE"];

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

/// As the server does with what is owed: it judges what is for this store, and
/// brings the rest to `other`, which takes it.
fn told(here: &Store, other: &Store) {
    for _ in 0..3 {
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
                _ => continue,
            };
            let hosted = at.hosted_space(space(uri)).unwrap().unwrap();
            at.space_wrote(&hosted, None, Did::new(did).unwrap(), *rev, data, now())
                .unwrap();
            here.space_outcome(&owed, Outcome::Told, now()).unwrap();
        }
    }
}

/// Two who have an account here write in the space of somebody who keeps it here,
/// and the later one is taken out. The keeper leaves without the space, an app
/// brings it after them, and they come home with `--replace-space`. Nothing is
/// owed to anybody any more before that. `running` is whether the server here runs while
/// they do, and so tells the old one again what the first run has it tell.
fn taken_out(name: &str, running: bool) {
    let scene = Scene::going(name);
    let own = scene.own();
    let dir = &scene.directory;
    let late = make_account(&scene.dir, "here.db", "late.test", "here.test", dir);
    let here = scene.here();
    open_to_all(&here, &scene.did, &own);
    write(&here, &scene.stays, &own, "one", "hello", &[]);
    write(&here, &late, &own, "two", "a rude word", &[]);
    told(&here, &here);
    take_out(&here, &own, &late);
    assert!(writer_at(&here, &own, &scene.stays).is_some());
    let mut meta = Vec::new();
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_meta_export(&hosted, &mut meta).unwrap();
    drop(here);
    scene.leave(&["--without-spaces"]).done();
    // An app brings the space after them.
    let there = scene.other.store();
    let who = there.account(&scene.did).unwrap().unwrap();
    there
        .space_meta_import(&who, space(&own), &mut &meta[..], now())
        .unwrap();
    assert_eq!(writer_at(&there, &own, &late), None);
    // The server that the space went to is told of who else has written in it, and not
    // of whoever was taken out.
    told(&scene.here(), &there);
    assert!(writer_at(&there, &own, &scene.stays).is_some());
    assert_eq!(writer_at(&there, &own, &late), None);

    let replace = ["--replace-space", &own];
    assert_eq!(scene.here().space_owed(10).unwrap(), []);
    scene.run(scene.in_args(), &replace).done();
    if running {
        told(&scene.here(), &there);
    }
    let finish = [&replace[..], &TOKEN].concat();
    scene.run(scene.in_args(), &finish).done();
    told(&scene.here(), &there);
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true));
    assert!(writer_at(&here, &own, &scene.stays).is_some());
    assert_eq!(writer_at(&there, &own, &late), None, "there");
    assert_eq!(
        writer_at(&here, &own, &late),
        None,
        "they have not written since they were taken out"
    );
}

#[test]
fn who_was_taken_out_before_they_left_is_not_back_when_they_come_home() {
    taken_out("running", true);
}

#[test]
fn who_was_taken_out_is_not_back_if_the_server_was_stopped_for_the_move() {
    taken_out("stopped", false);
}

/// Somebody moves here. Right after the old server has given its list of writers
/// for the last time, one who has an account here writes, which the old server
/// hears and takes. One was taken out there before that, and one let in.
fn meanwhile(name: &str, killed: bool) {
    let scene = Scene::coming(name);
    let own = scene.own();
    let dir = &scene.directory;
    let late = make_account(&scene.dir, "here.db", "late.test", "here.test", dir);
    let there = scene.other.store();
    open_to_all(&there, &scene.did, &own);
    write(&there, &scene.did, &own, "mine", "hello", &[]);
    write(&scene.here(), &late, &own, "two", "a rude word", &[]);
    told(&scene.here(), &there);
    assert!(writer_at(&there, &own, &late).is_some());
    scene.copy().done();
    // The second run finds what is new, and takes it at its last look.
    let (asked, hung) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (count, flag) = (asked.clone(), hung.clone());
    let (other, db, stays, uri) = (
        scene.other.clone(),
        scene.dir.file("here.db"),
        scene.stays.clone(),
        own.clone(),
    );
    let (gone, did, directory) = (late.clone(), scene.did.clone(), scene.directory.clone());
    scene.other.twist(move |req| {
        // Not before the directory names the new server.
        if directory.log(&did).len() < 2 {
            return None;
        }
        let there = other.store();
        if req.nsid == "com.atproto.space.listSpaces" && count.load(Ordering::SeqCst) == 0 {
            if writer_at(&there, &uri, &gone).is_some() {
                take_out(&there, &uri, &gone);
                enrol(&there, &uri, &[FAR]);
            }
            return None;
        }
        if req.nsid != META {
            return None;
        }
        let answer = other.answer(req);
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            let here = Store::open_existing(&db).unwrap();
            write(&here, &stays, &uri, "one", "hello", &[]);
            told(&here, &there);
            assert!(writer_at(&there, &uri, &stays).is_some());
            if killed {
                flag.store(true, Ordering::SeqCst);
                return Some(answer.hanging(40));
            }
        }
        Some(answer)
    });
    if killed {
        let mut args = scene.in_args();
        args.extend(TOKEN);
        let mut child = solarpds(&scene.dir, &args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..1200 {
            if hung.load(Ordering::SeqCst) || child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(hung.load(Ordering::SeqCst), "the last look was not come to");
        std::thread::sleep(Duration::from_millis(100));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(active(&scene.here(), &scene.did), Some(false));
    }
    scene.finish().done();
    assert!(asked.load(Ordering::SeqCst) > 0, "it did not look again");
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true));
    told(&here, &there);
    assert!(
        writer_at(&here, &own, &scene.stays).is_some(),
        "what the old server took after its last answer is known to nobody"
    );
    assert_eq!(writer_at(&here, &own, &late), None, "who was taken out");
    assert_eq!(members(&here, &own), Some(vec![FAR.to_owned()]));
}

#[test]
fn who_writes_after_the_last_look_is_on_the_list() {
    meanwhile("after-look", false);
}

#[test]
fn who_writes_after_the_last_look_is_on_the_list_if_the_program_was_killed_then() {
    meanwhile("after-kill", true);
}
