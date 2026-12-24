//! Somebody was away when a copy of the store was made and has come home since, and the
//! copy was put back. She gives the address of a server that she was never at, does what is
//! printed, and is told to give the address of the one that she comes from. That one is a
//! box at home, and sleeps at that hour. What she wrote in her space while she was away is
//! there.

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
use review32_leave::{pasted, printed};

/// Somebody who left, was away when the copy was made, wrote in her space there and came
/// home; and a store that was put back to that copy.
fn put_back(name: &str) -> Scene {
    let scene = Scene::going(name);
    let run = |line: &str| pasted(&scene.dir, line).done();
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "while away", &[]);
    scene.copy().done();
    scene.finish().done();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    scene
}

/// The word after a flag is another.
fn with(line: &str, flag: &str, word: &str) -> String {
    let (before, after) = line.split_once(&format!("{flag} ")).unwrap();
    let rest = after.split_once(' ').unwrap().1;
    format!("{before}{flag} {word} {rest}")
}

/// Whether what was said tells of a server that may only be asleep.
fn warns(said: &str) -> bool {
    said.contains("asleep") || said.contains("without --token")
}

/// She puts the address right in the command that says so. Then that server is asleep, or
/// she has mistyped it and nothing answers there.
fn puts_right(name: &str, mistyped: bool) {
    let scene = put_back(name);
    let third = Pds::start(&scene.dir, "third", &scene.directory);
    let mut args = scene.in_args();
    args[3] = &third.url;
    // By the DID, as a run by the name says.
    let give = format!("--handle {}", scene.did);
    scene
        .run(args.clone(), &[])
        .stopped(&["Invalid identifier", &give]);
    args[5] = &scene.did;
    let first = scene.run(args, &[]).stopped(&["Invalid identifier"]);
    let line = printed(&first, "solarpds move-in");
    if line.contains(&scene.other.url) {
        // It says which address is the right one, and only begins with that.
        assert!(!line.contains("--token"), "{line}");
        scene
            .other
            .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
        let from = if mistyped {
            "http://127.0.0.1:9"
        } else {
            &scene.other.url
        };
        let said = pasted(&scene.dir, &with(&line, "--from", from)).stopped(&[]);
        assert!(warns(&said) || said.contains(&scene.other.url), "{said}");
        assert_eq!(active(&scene.here(), &scene.did), Some(false), "{said}");
        scene.other.straight();
        let said = pasted(&scene.dir, &line).stopped(&["This finishes the move"]);
        pasted(&scene.dir, &printed(&said, "solarpds move-in")).done();
        let here = scene.here();
        assert_eq!(active(&here, &scene.did), Some(true));
        assert_eq!(
            notes(&here, &scene.did, &scene.own()),
            ["one", "two"],
            "{first}"
        );
        return;
    }
    let second = pasted(&scene.dir, &line).stopped(&["Invalid identifier"]);
    let mut third = String::new();
    if second.contains("the address of the server") && !warns(&first) && !warns(&second) {
        scene
            .other
            .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
        let from = if mistyped {
            "http://127.0.0.1:9"
        } else {
            &scene.other.url
        };
        third = pasted(&scene.dir, &with(&line, "--from", from)).said;
        scene.other.straight();
    }
    // And once it answers, from the beginning if that is where she still is.
    let mut last = pasted(&scene.dir, &with(&line, "--from", &scene.other.url)).said;
    let again = scene.copy().said;
    if again.contains("solarpds move-in") {
        last += &pasted(&scene.dir, &printed(&again, "solarpds move-in")).said;
    }
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{last}");
    assert_eq!(
        notes(&here, &scene.did, &scene.own()),
        ["one", "two"],
        "with a wrong address the first run said this:\n{first}\nThe command that it printed said \
         this:\n{second}\nand the same with the address put right, where nothing answered then:\n{third}\n\
         Once it answered:\n{last}{again}"
    );
}

#[test]
fn whoever_puts_the_address_right_while_that_server_sleeps_is_told_to_wait_first() {
    puts_right("r38-asleep", false);
}

#[test]
fn nor_does_a_mistyped_address_finish_the_move_without_what_is_at_the_right_one() {
    puts_right("r38-mistyped", true);
}
