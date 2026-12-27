//! Somebody comes home from another server, where she wrote more in a space of her own
//! and let somebody in. The policy and the members come in, and there is no room for the
//! repo, so she leaves that space at the other server, as the run says she can. What is
//! here of it is what she took along when she left: all of that has been there. Later she
//! goes back.
//!
//! A space that publishes who is in it has that written in her repo here by the run that
//! stopped, which gives the repo the day of that run. The question which of the two is to
//! stay calls that the day on which what is here was last changed or copied.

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
use std::process::Command;

/// Who is let in at the other server.
const LATER: &str = "did:plc:laterlaterlaterlaterlate";

/// How many long notes there are. All of them are larger than what a run keeps free for
/// others who live here.
const MANY: usize = 3_400;

/// Writes many long ones, some at a time.
fn write_many(store: &Store, did: &str, uri: &str) {
    let who = store.account(did).unwrap().unwrap();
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

/// Runs `move-in` where there is room for the repo in a file, and not in the store.
fn with_room_for_it_once(scene: &Scene) {
    let program = solarpds(&scene.dir, &scene.in_args());
    let limit = "trap '' XFSZ; ulimit -f 34680; exec \"$0\" \"$@\"";
    let ran = Command::new("sh")
        .current_dir(&scene.dir.0)
        .args(["-c", limit])
        .arg(program.get_program())
        .args(program.get_args())
        .output()
        .unwrap();
    Ran::of(&ran).stopped(&["Its policy and members are here from"]);
}

/// Leaves the space where it is after all, and finishes the move.
fn left_there(scene: &Scene) {
    let own = scene.own();
    let leaving = ["--leave-space", own.as_str()];
    scene.run(scene.in_args(), &leaving).done();
    let last = [&leaving[..], &["--token", "12345-ABCDE"]].concat();
    scene.run(scene.in_args(), &last).done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
}

/// She has the space here first, takes it along, and leaves it there when she comes home.
fn home_without_it(name: &str, published: bool) -> Scene {
    let scene = Scene::going(name);
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], published);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    // The store is about as large as a file may be before anything comes.
    write_many(&scene.here(), &scene.did, &scene.far());
    scene.leave(&[]).done();
    let there = scene.other.store();
    write_many(&there, &scene.did, &own);
    enrol(&there, &own, &[LATER]);
    with_room_for_it_once(&scene);
    left_there(&scene);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
    scene
}

/// The days that a question names of what is here and of what is there.
fn days(asked: &str) -> (String, String) {
    let mut days = asked
        .split("at revision ")
        .skip(1)
        .map(|rest| rest.split(' ').nth(2).unwrap().to_owned());
    (days.next().unwrap(), days.next().unwrap())
}

/// She goes back with no flag. If she is asked, she keeps what is said to have been
/// changed or copied last.
#[track_caller]
fn what_was_written_last_is_kept(scene: &Scene) {
    let own = scene.own();
    let ran = scene.leave(&[]);
    if !ran.ok {
        says(&ran.said, "is to be said first");
        let (here, elsewhere) = days(&ran.said);
        let keep = if here > elsewhere && ran.said.contains("(last changed or copied here)") {
            "--replace-space"
        } else {
            "--leave-space"
        };
        scene.leave(&[keep, &own]).done();
        let there = notes(&scene.other.store(), &scene.did, &own);
        assert!(
            there.len() > MANY,
            "what is here is said to be of {here} and what is there of {elsewhere}; with {keep} \
             the {MANY} notes that were written last are nowhere, and {there:?} is what is \
             there:\n{}",
            ran.said
        );
        return;
    }
    let there = notes(&scene.other.store(), &scene.did, &own);
    assert!(there.len() > MANY, "{}", ran.said);
}

#[test]
fn whoever_goes_by_the_days_keeps_what_was_written_last() {
    what_was_written_last_is_kept(&home_without_it("r35-day", false));
}

#[test]
fn whoever_goes_by_the_days_keeps_what_was_written_last_where_it_is_published_who_is_in() {
    what_was_written_last_is_kept(&home_without_it("r35-day-published", true));
}
