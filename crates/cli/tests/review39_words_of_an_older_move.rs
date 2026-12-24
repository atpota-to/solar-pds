//! She came here twice: long ago from one server, without her spaces, and then home from the
//! one that she had gone on to, with all that she has there. A copy of the store from while
//! she was away is put back. `docs/power.md` sends her to the first run of the `move-in` that
//! she came by, and says that the address of an earlier server does no harm: that run names
//! the last one by the directory's log. She takes the older of the two commands, with what it
//! said of her spaces, and does what is printed.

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

use common::TempDir;
use mover::*;
use review31_moving::Scene;
use review32_leave::{pasted, printed};
use solarpds_store::Store;

/// `older` are the words that the older command has of her spaces, for the space of this name.
fn does_as_printed(name: &str, older: fn(&str) -> Vec<&str>) {
    let dir = TempDir::new(&format!("r39-{name}"));
    let directory = Directory::start();
    let other = Pds::start(&dir, "other", &directory);
    let earlier = Pds::start(&dir, "earlier", &directory);
    drop(Store::open(&dir.file("here.db")).unwrap());
    let did = make_account(&dir, "earlier.db", "mover.test", "earlier.test", &directory);
    let stays = make_account(&dir, "here.db", "stays.test", "here.test", &directory);
    let scene = Scene {
        dir,
        directory,
        other,
        did,
        stays,
    };
    let run = |line: &str| pasted(&scene.dir, line).done();
    let own = scene.own();
    let there = earlier.store();
    found(&there, &scene.did, &own, &[&scene.stays], false);
    write(&there, &scene.did, &own, "old", "at first", &[]);
    let mut first = scene.in_args();
    first[3] = &earlier.url;
    first.extend(older(&own));
    scene.run(first.clone(), &[]).done();
    scene.run(first.clone(), &["--token", "12345-ABCDE"]).done();
    // She makes the space anew here, and it goes along with her.
    let here = scene.here();
    found(&here, &scene.did, &own, &[&scene.stays], false);
    write(&here, &scene.did, &own, "one", "here", &[]);
    drop(here);
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "while away", &[]);
    scene.copy().done();
    scene.finish().done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one", "two"]);
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");

    // The older command, and what is printed.
    let mut all = scene.run(first, &[]).stopped(&[&scene.other.url]);
    let begins = printed(&all, "solarpds move-in");
    assert!(begins.contains(&scene.other.url), "{all}");
    let second = pasted(&scene.dir, &begins).stopped(&["This finishes the move"]);
    let last = pasted(&scene.dir, &printed(&second, "solarpds move-in")).done();
    all += &second;
    all += &last;
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{all}");
    assert_eq!(
        notes(&here, &scene.did, &own),
        ["one", "two"],
        "her notes in {own}, which are at {} still, where she is deactivated now ({:?}). She was told \
         this:\n{all}",
        scene.other.url,
        active(&scene.other.store(), &scene.did)
    );
}

#[test]
fn without_spaces_of_the_older_command_does_not_leave_them_at_the_last_server() {
    does_as_printed("older-without", |_| vec!["--without-spaces"]);
}

#[test]
fn nor_does_a_space_that_was_left_at_the_first_one() {
    does_as_printed("older-leave", |own| vec!["--leave-space", own]);
}
