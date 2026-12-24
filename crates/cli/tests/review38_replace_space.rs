//! Somebody went to a server from before spaces, without them. It has them since, and she
//! made her space there anew, wrote in it, and came home with `--replace-space`, as the
//! first run asked her to choose. Then the store was put back to a copy from while she was
//! away. `docs/power.md` sends her to the first run of the `move-in` that she came by, which
//! has that flag, and says that it prints the command that finishes her move once more "with
//! what it has in spaces at the other server".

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
fn what_she_chose_to_have_comes_or_she_is_told_before_it_is_left_behind() {
    let scene = Scene::going("r38-replace");
    let run = |line: &str| pasted(&scene.dir, line).done();
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&["--without-spaces"]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[&scene.stays], false);
    write(&there, &scene.did, &own, "two", "while away", &[]);
    drop(there);
    scene.copy().stopped(&["--replace-space"]);
    let chosen = ["--replace-space", own.as_str()];
    let line = printed(
        &scene.run(scene.in_args(), &chosen).done(),
        "solarpds move-in",
    );
    pasted(&scene.dir, &line).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["two"]);
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");

    // The same first run, and the command that it prints.
    let first = scene
        .run(scene.in_args(), &chosen)
        .stopped(&["finishes the move"]);
    if first.contains(&own) {
        // It says something of that space, and that is enough here.
        return;
    }
    let last = pasted(&scene.dir, &printed(&first, "solarpds move-in")).said;
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{last}");
    assert_eq!(
        notes(&here, &scene.did, &own),
        ["two"],
        "with --replace-space {own} the first run said this:\n{first}\nand that command this, which \
         has deactivated her at the other server ({:?}):\n{last}",
        active(&scene.other.store(), &scene.did)
    );
}
