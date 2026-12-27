//! Somebody made her space anew at the server that she was away at, wrote in it, and came
//! home with `--replace-space`, as the first run asked her to choose. The store was put back
//! to a copy from while she was away, and `docs/power.md` sends her to the first run of the
//! `move-in` that she came by.
//!
//! She has forgotten her password there. She does what is printed, holds her account there
//! for gone, and runs the command for that. It is refused as well, and says to run it again
//! with the right password. So she has the password reset, and does that, or begins with the
//! command that she came by. She is on her way still, and has lived here at no time since the
//! copy.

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

/// Once she has the right password she begins anew, or runs the last command again.
#[track_caller]
fn has_what_she_asked_for(name: &str, anew: bool) {
    let scene = Scene::going(name);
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
    let first = format!(
        "solarpds move-in here.db --from {} --handle {} --password <password> --hostname here.test \
         --plc {} --replace-space {own}",
        scene.other.url, scene.did, scene.directory.url
    );
    pasted(&scene.dir, &printed(&run(&first), "solarpds move-in")).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["two"]);
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");

    let mut all = String::new();
    let mut does = |line: &str| {
        let said = pasted(&scene.dir, line).said;
        all.push_str(&format!("$ {line}\n{said}\n"));
        said
    };
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.server.createSession").then(|| {
            let words = "Invalid identifier or password";
            Reply::error(401, "AuthenticationRequired", words)
        })
    });
    let said = does(&first);
    let told = said.contains("--replace-space is left out");
    let second = printed(&said, "solarpds move-in");
    let said = does(&second);
    assert!(said.contains("Run this same command again with the name and the password"));
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    // A run that finishes a move replaces nothing by now. The first of the two has said so,
    // and what brings it (`move_ways_on.rs` does that).
    if told {
        return;
    }
    scene.other.straight();
    if anew {
        let said = does(&first);
        does(&printed(&said, "solarpds move-in"));
    } else {
        does(&second);
    }
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true), "{all}");
    assert_eq!(
        notes(&here, &scene.did, &own),
        ["two"],
        "what she wrote at the other server in {own} was left behind there, though she asked for it \
         with --replace-space, and she is active there: {:?}\n{all}",
        active(&scene.other.store(), &scene.did)
    );
}

#[test]
fn a_refused_run_does_not_make_her_one_who_lives_here() {
    has_what_she_asked_for("r40-marked-anew", true);
}

#[test]
fn and_the_command_that_she_is_to_run_again_has_what_she_asked_for_in_it() {
    has_what_she_asked_for("r40-marked-again", false);
}
