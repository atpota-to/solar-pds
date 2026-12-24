//! What was tried of the ninth reading, of what `move-in` does, and held: what is here and
//! known to be later than at the old server stays with `--replace-space` in a run that
//! finishes a move, and what the directory's log has for the last server does nothing in a
//! shell or at a terminal, however it is written.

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
use solarpds_repo::plc;

/// She has come here with `--replace-space` for each of her spaces, has lived here since, and
/// was deactivated by hand. The same first run once more, and the command that it prints. The
/// members of none of them were changed.
#[test]
fn what_is_known_to_be_later_here_stays_with_replace_space_too() {
    let scene = Scene::coming("r39-later-here");
    let own = room(&scene.did, "own");
    let gone = room(&scene.did, "gone");
    let far = scene.far();
    let there = scene.other.store();
    for uri in [&own, &gone] {
        found(&there, &scene.did, uri, &[&scene.stays, FAR], true);
        write(&there, &scene.did, uri, "one", "x", &[]);
    }
    write(&there, &scene.did, &far, "one", "x", &[]);
    drop(there);
    let chosen = [
        "--replace-space",
        own.as_str(),
        "--replace-space",
        gone.as_str(),
        "--replace-space",
        far.as_str(),
    ];
    scene.run(scene.in_args(), &chosen).done();
    scene.finish().done();
    let here = scene.here();
    for uri in [&own, &far] {
        write(&here, &scene.did, uri, "two", "since", &[]);
    }
    let hosted = here.hosted_space(space(&gone)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    let so = || [&own, &gone, &far].map(|uri| (members(&here, uri), notes(&here, &scene.did, uri)));
    let before = so();
    let line = format!("solarpds deactivate here.db {}", scene.did);
    pasted(&scene.dir, &line).done();
    let first = scene
        .run(scene.in_args(), &chosen)
        .stopped(&["This finishes the move", "--replace-space is left out"]);
    // The command does not take the flag along any more, and heeds it no more than before
    // where somebody gives it all the same.
    let line = printed(&first, "solarpds move-in");
    assert_eq!(line.matches("--replace-space").count(), 0, "{line}");
    let line = format!("{line} {}", chosen.join(" "));
    let last = pasted(&scene.dir, &line).done();
    assert_eq!(active(&here, &scene.did), Some(true));
    assert_eq!(before, so(), "{last}");
}

/// Has the directory say of the one who moves that they were at `address`, and are here again.
fn was_at(scene: &Scene, address: &str) {
    let ours = scene.here().plc_rotation_key().unwrap();
    for address in [address, "https://here.test"] {
        let mut state = scene.directory.state(&scene.did);
        state.services[0].1.endpoint = address.to_owned();
        let prev = plc::cid(scene.directory.log(&scene.did).last().unwrap()).unwrap();
        let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
        scene.directory.take(&scene.did, op);
    }
    plc::check_log(&scene.did, &scene.directory.log(&scene.did)).unwrap();
}

#[test]
fn an_address_in_the_log_is_a_word_to_a_shell_and_plain_at_a_terminal() {
    for (n, (address, is_said)) in [
        (
            "http://127.0.0.1:9/$(touch${IFS}a)';touch${IFS}b;'`touch${IFS}c`&touch${IFS}d",
            true,
        ),
        ("https://x.test/\u{1b}[2J", false),
        ("https://x.test/\nsolarpds activate", false),
        ("https://x.test/\u{202e}tset", false),
        ("--plc", false),
        ("https://", false),
    ]
    .into_iter()
    .enumerate()
    {
        let scene = Scene::coming(&format!("r39-address-{n}"));
        scene.copy().done();
        scene.finish().done();
        was_at(&scene, address);
        let line = format!("solarpds deactivate here.db {}", scene.did);
        pasted(&scene.dir, &line).done();
        let said = scene.copy().stopped(&["names this server"]);
        let plain = |c: char| c == '\n' || c.is_ascii_graphic() || c == ' ';
        assert!(said.chars().all(plain), "{said:?}");
        assert_eq!(said.contains("The directory's log"), is_said, "{said}");
        if !is_said {
            continue;
        }
        let line = said
            .lines()
            .find(|it| it.starts_with("  solarpds"))
            .unwrap();
        // It is asked, as it stands in the log, and nothing else is done.
        let ran = pasted(&scene.dir, line).stopped(&[&format!("asking {address} for")]);
        for file in ["a", "b", "c", "d"] {
            assert!(!scene.dir.0.join(file).exists(), "{line}\n{ran}");
        }
    }
}

/// The address that was given is the last one's, in capitals or with a slash at the end, and
/// so is this server's name.
#[test]
fn the_same_address_written_otherwise_is_no_other_server() {
    let scene = Scene::going("r39-written");
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    let line = format!("solarpds deactivate here.db {}", scene.did);
    pasted(&scene.dir, &line).done();
    let url = format!("{}/", scene.other.url);
    let mut args = scene.in_args();
    args[3] = &url;
    args[9] = "Here.Test";
    let said = scene.run(args, &[]).stopped(&["This finishes the move"]);
    assert!(!said.contains("The directory's log"), "{said}");
}
