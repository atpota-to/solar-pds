//! Somebody was away at a server that has two addresses: the one that she knows it by, and
//! the one that the PLC directory has for it, as with many servers behind one door. She made
//! her space there anew and wrote in it, and came home with `--replace-space`, as the first
//! run asked her to choose. Then the store was put back to a copy from while she was away.
//! `docs/power.md` sends her to the first run of the `move-in` that she came by.
//!
//! That run names both addresses, with a command for each. Either has to bring what she chose,
//! or to say before anything is left behind that it is asked for again.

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
use review32_leave::{pasted, pds_does, printed};

/// She takes the first or the last of the commands that the first run prints, and then what
/// that prints, until she is active here.
#[track_caller]
fn brings_what_she_chose(name: &str, first: bool) {
    let scene = Scene::going(name);
    let run = |line: &str| pasted(&scene.dir, line).done();
    let door = Pds::start(&scene.dir, "other", &scene.directory);
    let host = scene.other.clone();
    door.twist(move |req| Some(pds_does(&host, req)));
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    let mut out = scene.out_args();
    out[4] = &door.url;
    out.extend(["--address-in-did", &scene.other.url]);
    scene.run(out, &["--without-spaces"]).done();
    assert_eq!(scene.directory.endpoint(&scene.did), scene.other.url);
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[&scene.stays], false);
    write(&there, &scene.did, &own, "two", "while away", &[]);
    drop(there);
    let mut back = scene.in_args();
    back[3] = &door.url;
    scene.run(back.clone(), &[]).stopped(&["--replace-space"]);
    let chosen = ["--replace-space", own.as_str()];
    let line = printed(&scene.run(back.clone(), &chosen).done(), "solarpds move-in");
    pasted(&scene.dir, &line).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["two"]);
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");

    // The same first run, and what is printed from then on.
    let mut all = scene.run(back, &chosen).stopped(&["two are one server"]);
    let mut said = all.clone();
    for _ in 0..4 {
        let part = match said.split_once("If the two are one server") {
            Some((one, _)) if first => one,
            Some((_, other)) => other,
            None => &said,
        };
        let line = printed(part, "solarpds move-in");
        // A run that finishes a move replaces nothing by now. It says so once for both
        // commands, and what brings it (`move_ways_on.rs` does that).
        if said.contains("--replace-space is left out") {
            return;
        }
        said = pasted(&scene.dir, &line).said;
        all.push_str(&format!("\n$ {line}\n{said}"));
        if active(&scene.here(), &scene.did) == Some(true) {
            break;
        }
    }
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{all}");
    assert_eq!(
        notes(&here, &scene.did, &own),
        ["two"],
        "she chose with --replace-space {own}, and is active there: {:?}\n{}",
        active(&scene.other.store(), &scene.did),
        all.replace(&door.url, "<THE DOOR>")
            .replace(&scene.other.url, "<THE SERVER BEHIND IT>")
    );
}

#[test]
fn the_command_for_the_address_that_the_directory_has_brings_what_she_chose() {
    brings_what_she_chose("r40-door-first", true);
}

#[test]
fn and_so_does_the_one_for_the_address_that_she_gave() {
    brings_what_she_chose("r40-door-last", false);
}
