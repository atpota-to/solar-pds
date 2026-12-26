//! A space of somebody's own comes home. Its repo is in a file beside the store
//! before its policy and members are taken in, and goes into the store after them.
//! That takes as long as the repo is large, and as much room once more. If it stops
//! there, because the disk is full or somebody stops it, the same command goes on with
//! it. If the space is then left at the other server after all, whoever was let in there,
//! once what was not for them had been deleted there, can read it here: that is said.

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
use solarpds_store::Store;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::RepoPath;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Who is let in at the other server, once what was not for them is deleted.
const LATER: &str = "did:plc:laterlaterlaterlaterlate";

/// How many long notes there are. All of them are larger than what a run keeps free for
/// others who live here.
const MANY: usize = 3_400;

/// Writes one that is not for everybody and many long ones, some at a time.
fn write_many(store: &Store, did: &str, uri: &str) {
    let who = store.account(did).unwrap().unwrap();
    write(store, did, uri, "secret", "not for everybody", &[]);
    let long = "long ".repeat(1_000);
    let all: Vec<(String, Vec<u8>)> = (0..MANY)
        .map(|n| (format!("{NOTE}/n{n}"), note(&format!("{n} {long}"), &[])))
        .collect();
    for some in all.chunks(100) {
        let some: Vec<SpaceWrite<'_>> = some
            .iter()
            .map(|(path, record)| SpaceWrite::Put {
                path: RepoPath::new(path).unwrap(),
                record,
            })
            .collect();
        store.space_write(&who, space(uri), &some, now()).unwrap();
    }
}

/// Deletes the one that is not for everybody.
fn unwrite(store: &Store, did: &str, uri: &str) {
    let who = store.account(did).unwrap().unwrap();
    let path = format!("{NOTE}/secret");
    let delete = SpaceWrite::Delete {
        path: RepoPath::new(&path).unwrap(),
        or_nothing: false,
    };
    store
        .space_write(&who, space(uri), &[delete], now())
        .unwrap()
        .unwrap();
}

/// Somebody who went to the other server with a space of her own, has deleted a note
/// in it there since, and has let somebody in after that.
fn about_to_come(name: &str) -> Scene {
    let scene = Scene::going(name);
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write_many(&scene.here(), &scene.did, &own);
    scene.leave(&[]).done();
    let there = scene.other.store();
    unwrite(&there, &scene.did, &own);
    enrol(&there, &own, &[LATER]);
    scene
}

/// Leaves the space where it is, or all of them, and finishes the move. Whoever was let
/// in at the other server can read here what was deleted there before, and both runs say
/// so.
#[track_caller]
fn it_is_said_who_reads_the_old(scene: &Scene, without: bool) {
    let own = scene.own();
    let words = if without {
        vec!["--without-spaces"]
    } else {
        vec!["--leave-space", own.as_str()]
    };
    let last = [&words[..], &["--token", "12345-ABCDE"]].concat();
    for words in [words, last] {
        let said = scene.run(scene.in_args(), &words).done();
        says(
            &said,
            "whoever was let in there since can read what is here from before once",
        );
    }
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true));
    assert!(notes(&here, &scene.did, &own).contains(&"secret".to_owned()));
    assert!(members(&here, &own).unwrap().contains(&LATER.to_owned()));
}

/// Runs `move-in` where a file may be no larger than some MiB, which the repo in a
/// file is not, and what is written to the store for it is. With as much room on a
/// disk that is really full it ends in the same way.
fn with_room_for_it_once(scene: &Scene, words: &[&str]) {
    let program = solarpds(&scene.dir, &[&scene.in_args(), words].concat());
    let limit = "trap '' XFSZ; ulimit -f 34680; exec \"$0\" \"$@\"";
    let ran = Command::new("sh")
        .current_dir(&scene.dir.0)
        .args(["-c", limit])
        .arg(program.get_program())
        .args(program.get_args())
        .output()
        .unwrap();
    let ran = Ran::of(&ran);
    assert!(!ran.ok, "there was room for both:\n{}", ran.said);
    says(&ran.said, &format!("{}: database: ", scene.own()));
    says(
        &ran.said,
        "once that is put right, run this same command again, which goes on from there",
    );
}

#[test]
fn who_can_read_here_what_was_deleted_there_is_said_after_a_disk_was_full() {
    let scene = about_to_come("room-once");
    with_room_for_it_once(&scene, &[]);
    it_is_said_who_reads_the_old(&scene, false);
}

#[test]
fn it_is_said_as_well_of_a_move_without_spaces() {
    let scene = about_to_come("room-without");
    with_room_for_it_once(&scene, &[]);
    it_is_said_who_reads_the_old(&scene, true);
}

/// The same command goes on once there is room, and asks nothing.
#[test]
fn it_goes_on_once_there_is_room() {
    let scene = about_to_come("room-again");
    let own = scene.own();
    with_room_for_it_once(&scene, &[]);
    let mut said = scene.copy().done();
    said += &scene.finish().done();
    assert!(!said.contains("an earlier run"), "{said}");
    let here = scene.here();
    let who = vec![FAR.to_owned(), LATER.to_owned()];
    assert_eq!(members(&here, &own), Some(who));
    let what = notes(&here, &scene.did, &own);
    assert_eq!(what, notes(&scene.other.store(), &scene.did, &own));
    assert!(!what.contains(&"secret".to_owned()));
}

/// Each server has a space of that name that the other knows nothing of. What is
/// there was to take the place of what is here, there was no room for it, and the
/// owner leaves both as they are after all. What is here was never there.
fn left_after_no_room(name: &str) -> Scene {
    let scene = Scene::going(name);
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "years", "only here", &[]);
    // The store is as large as a file may be before anything comes.
    write_many(&scene.here(), &scene.did, &scene.far());
    let leaving = ["--leave-space", own.as_str()];
    scene.leave(&leaving).done();
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[LATER], false);
    write_many(&there, &scene.did, &own);
    with_room_for_it_once(&scene, &["--replace-space", &own]);
    scene.run(scene.in_args(), &leaving).done();
    let last = [&leaving[..], &["--token", "12345-ABCDE"]].concat();
    scene.run(scene.in_args(), &last).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["years"]);
    scene
}

/// So to go back and come home again with no flag is not to have it replaced.
#[test]
fn what_was_left_as_it_is_after_that_is_not_replaced_later_unasked() {
    let scene = left_after_no_room("room-other");
    let own = scene.own();
    let mut said = String::new();
    for run in [Scene::leave, |scene: &Scene, _: &[&str]| scene.copy()] {
        let ran = run(&scene, &[]);
        said += &ran.said;
        if !ran.ok {
            says(&ran.said, "--replace-space");
            return;
        }
    }
    assert!(
        notes(&scene.here(), &scene.did, &own).contains(&"years".to_owned()),
        "what was written here only is gone, and nothing was asked:\n{said}"
    );
}

/// The same, and the way out asks which of the two is to stay. She leaves both as they
/// are once more, and is told that what is here stays in this store. To come home with
/// no flag is not to have it replaced either.
#[test]
fn what_was_left_as_it_is_twice_is_not_replaced_later_unasked() {
    let scene = left_after_no_room("room-other-twice");
    let own = scene.own();
    scene.leave(&["--leave-space", own.as_str()]).done();
    let ran = scene.copy();
    assert!(
        notes(&scene.here(), &scene.did, &own).contains(&"years".to_owned()),
        "what was written here only is gone, and nothing was asked:\n{}",
        ran.said
    );
    assert!(!ran.ok);
    says(&ran.said, "--replace-space");
}

/// Somebody stops it while the repo goes into the store, which takes about a second
/// for these thousand notes.
#[test]
fn who_can_read_here_what_was_deleted_there_is_said_after_a_run_was_stopped() {
    let scene = about_to_come("room-stopped");
    let own = scene.own();
    let mut child = solarpds(&scene.dir, &scene.in_args())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let here = scene.here();
    let since = Instant::now();
    while members(&here, &own).is_none_or(|who| !who.contains(&LATER.to_owned())) {
        assert!(child.try_wait().unwrap().is_none(), "it is over");
        assert!(since.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(1));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    it_is_said_who_reads_the_old(&scene, false);
}
