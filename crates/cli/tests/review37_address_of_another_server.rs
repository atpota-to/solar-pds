//! Somebody was away when a copy of the store was made and has come home since, and the
//! copy was put back. Whoever runs this server brings one after the other home, and gives
//! the address of a server that another of them came from. That one answers, and does not
//! know her. What she wrote in her space while she was away is at the server that she did
//! come from, and what is printed is done.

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

#[test]
fn whoever_gives_the_address_of_another_server_has_all_of_it_with_the_right_one() {
    let scene = put_back("r37-address");
    let third = Pds::start(&scene.dir, "third", &scene.directory);
    let mut args = scene.in_args();
    args[3] = &third.url;
    let first = scene.run(args, &[]).stopped(&["Invalid identifier"]);
    let (mut second, mut last) = (String::new(), String::new());
    // A word about the address is enough.
    if first.contains("solarpds move-in") && !first.contains("the address") {
        second = pasted(&scene.dir, &printed(&first, "solarpds move-in")).said;
        if second.contains("solarpds activate") && !second.contains("the address") {
            last = pasted(&scene.dir, &printed(&second, "solarpds activate")).said;
        }
    }
    // And then with the right one.
    let again = scene.copy().said;
    let mut then = String::new();
    if again.contains("solarpds move-in") {
        then = pasted(&scene.dir, &printed(&again, "solarpds move-in")).said;
    }
    let after = scene.finish().said;
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{again}\n{then}");
    assert_eq!(
        notes(&here, &scene.did, &scene.own()),
        ["one", "two"],
        "with the address of another server the first run said:\n{first}\nThe command that it \
         printed said:\n{second}\nand the one that this printed:\n{last}\nWith the right address \
         the first run said:\n{again}\n{then}\nand the second:\n{after}"
    );
}
