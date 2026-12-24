//! She came home with `--replace-space`, to have what she had written at the other server in
//! the place of what was here. A copy of the store from while she was away is put back, so she
//! is active nowhere, and she begins with the first run of the same command, as
//! `docs/power.md` says. The other server does not let her in at first: she has mistyped the
//! password, or it is asleep.
//!
//! That run prints a command that finishes the move or `says what to do`. It has not all that
//! she gave, and nothing says so.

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
use review32_leave::{pasted, printed, straight};

/// What she does after the first run.
#[derive(PartialEq, Eq)]
enum Then {
    /// She runs what is printed, sees that it was the password, and puts that right in the
    /// first command, and runs what that prints.
    BeginsAgain,
    /// The same, and she puts it right in the command that was printed: `Run this same
    /// command again with the name and the password`.
    PutsItRight,
    /// She waits until the server answers, and runs what is printed.
    Waits,
}

#[track_caller]
fn has_what_she_chose(name: &str, says: fn() -> Reply, then: &Then) {
    let scene = Scene::going(name);
    let (own, did) = (scene.own(), &scene.did);
    found(&scene.here(), did, &own, &[&scene.stays], false);
    write(&scene.here(), did, &own, "one", "before", &[]);
    scene.leave(&["--without-spaces"]).done();
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    found(&there, did, &own, &[&scene.stays], false);
    write(&there, did, &own, "two", "while away", &[]);
    let first = format!(
        "solarpds move-in here.db --from {} --handle {did} --password <password> --hostname \
         here.test --plc {} --replace-space {own}",
        scene.other.url, scene.directory.url
    );
    run(&printed(&run(&first), "solarpds move-in"));
    assert_eq!(notes(&scene.here(), did, &own), ["two"]);
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");

    let mut all = String::new();
    let mut goes = |line: &str| {
        let ran = pasted(&scene.dir, line);
        all.push_str(&format!("$ {line}\n{}\n", ran.said));
        ran.said
    };
    scene.other.twist(move |_| Some(says()));
    let said = goes(&first);
    let second = printed(&said, "solarpds move-in");
    let told = said
        .lines()
        .any(|line| !line.contains("solarpds move-in") && line.contains("--replace-space"));
    if *then != Then::Waits {
        goes(&second);
    }
    straight(&scene);
    let last = match then {
        Then::BeginsAgain => printed(&goes(&first), "solarpds move-in"),
        Then::PutsItRight | Then::Waits => second,
    };
    goes(&last);
    assert_eq!(active(&scene.here(), did), Some(true), "{all}");
    let has = notes(&scene.here(), did, &own);
    assert!(
        has == ["two"] || told,
        "she has {has:?} here, and what she chose is at the other server, where she is not active \
         any more:\n{}",
        all.replace(did.as_str(), "<HER>")
    );
}

fn refused() -> Reply {
    let words = "Invalid identifier or password";
    Reply::error(401, "AuthenticationRequired", words)
}

#[test]
fn whoever_is_on_the_way_is_not_said_to_live_here_after_a_wrong_password() {
    has_what_she_chose("r40-begins", refused, &Then::BeginsAgain);
}

#[test]
fn nor_does_the_command_that_is_printed_for_it_leave_out_what_was_asked_for() {
    has_what_she_chose("r40-right", refused, &Then::PutsItRight);
}

#[test]
fn nor_the_one_that_is_printed_while_the_server_is_asleep() {
    let asleep = || Reply::error(502, "BadGateway", "Bad gateway");
    has_what_she_chose("r40-waits", asleep, &Then::Waits);
}
