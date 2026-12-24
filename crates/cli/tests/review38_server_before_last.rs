//! Somebody came here from one server, went on to a second, and came home from there. The
//! copy of the store that is put back is from while she was at the second. She has come by
//! two `move-in` commands, and takes the older one: the first server still has her account
//! as she left it, and lets her in. The directory's log, which is read in every run, says
//! which server she was at last.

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

#[test]
fn whoever_takes_the_older_of_two_commands_has_all_of_it_or_is_told_of_the_other_server() {
    let scene = Scene::coming("r38-before-last");
    let run = |line: &str| pasted(&scene.dir, line).done();
    let own = scene.own();
    let first = scene.other.store();
    found(&first, &scene.did, &own, &[&scene.stays], false);
    write(&first, &scene.did, &own, "one", "at the first", &[]);
    scene.copy().done();
    scene.finish().done();

    let second = Pds::start(&scene.dir, "second", &scene.directory);
    let mut out = scene.out_args();
    out[4] = &second.url;
    scene.run(out, &[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = second.store();
    write(&there, &scene.did, &own, "two", "at the second", &[]);
    let mut home = scene.in_args();
    home[3] = &second.url;
    scene.run(home.clone(), &[]).done();
    scene.run(home.clone(), &["--token", "12345-ABCDE"]).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one", "two"]);
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));

    // The address of the first.
    let said = scene.copy().stopped(&["names this server"]);
    if said.contains(&second.url) {
        return;
    }
    let ran = pasted(&scene.dir, &printed(&said, "solarpds move-in")).said;
    // And of the second, once that is noticed.
    let again = scene.run(home.clone(), &[]).said;
    let last = scene.run(home, &["--token", "12345-ABCDE"]).said;
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true));
    assert_eq!(
        notes(&here, &scene.did, &own),
        ["one", "two"],
        "the first run said:\n{said}\nThe command that it printed said:\n{ran}\nWith the address of \
         {}, where she was last, the first run then said:\n{again}\nand the second:\n{last}",
        second.url
    );
}
