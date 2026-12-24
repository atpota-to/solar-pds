//! Somebody was away when a copy of the store was made and has come home since, and the
//! copy was put back. What she wrote in her space while she was away is only at the other
//! server, and the command that finishes her move once more brings it.
//!
//! She mistypes the password in the first run. It says what to do if she has no account
//! there any more, with a command, and she runs that with the same password. Then she sees
//! what was wrong and begins again at the first run, with the right one, as step 3 of
//! docs/power.md says.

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

/// The command that finishes the move, if one is printed, and else the one that makes the
/// account active here.
fn told(said: &str) -> String {
    let begins = ["solarpds move-in", "solarpds activate"];
    let begins = begins.into_iter().find(|begins| said.contains(begins));
    printed(said, begins.unwrap())
}

fn refused() -> Reply {
    let words = "Invalid identifier or password";
    Reply::error(401, "AuthenticationRequired", words)
}

/// With `between` run after the first refusal, or not.
fn begins_again(name: &str, between: bool) {
    let scene = put_back(name);
    scene.other.twist(|_| Some(refused()));
    let first = scene.copy().stopped(&["Invalid identifier or password"]);
    let mut second = String::new();
    if between && first.contains("solarpds move-in") {
        second = pasted(&scene.dir, &told(&first)).stopped(&["Invalid identifier or password"]);
    }
    scene.other.straight();
    let third = scene.copy().stopped(&[&scene.did]);
    let line = told(&third);
    let last = pasted(&scene.dir, &line).said;
    let after = scene.finish().said;
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{last}");
    assert_eq!(
        notes(&here, &scene.did, &scene.own()),
        ["one", "two"],
        "with the wrong password the first run said:\n{first}\nand the command that it \
         printed:\n{second}\nWith the right one the first run said:\n{third}\nand what it names, \
         {line}, said:\n{last}\nand the second run after that:\n{after}"
    );
}

#[test]
fn whoever_begins_again_with_the_right_password_has_all_of_it() {
    begins_again("r37-again", false);
}

#[test]
fn also_after_the_printed_command_was_run_with_the_wrong_one() {
    begins_again("r37-between", true);
}
