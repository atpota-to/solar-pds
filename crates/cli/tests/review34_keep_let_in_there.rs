//! Somebody goes back to a server that has a space of theirs from before. Since then
//! they have deleted something in it here, and let somebody in after that. The other
//! server takes the policy and the members, and does not take the repo: they are two
//! requests, and whichever goes first lies with what the other was. The run says what to
//! do then: run it again, `--leave-space` for that one, or `--without-spaces`. With one
//! of the last two, whoever was let in here can read there what was deleted here before
//! they came. The owner is told so when they are to choose, and once more afterwards.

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

use mover::*;
use review31_moving::Scene;
use solarpds_store::Store;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::RepoPath;

/// Who is let in here, once what was not for them is deleted here.
const LATER: &str = "did:plc:laterlaterlaterlaterlate";

/// Deletes one note of the account's.
fn unwrite(store: &Store, did: &str, uri: &str, key: &str) {
    let who = store.account(did).unwrap().unwrap();
    let path = format!("{NOTE}/{key}");
    let delete = SpaceWrite::Delete {
        path: RepoPath::new(&path).unwrap(),
        or_nothing: false,
    };
    store
        .space_write(&who, space(uri), &[delete], now())
        .unwrap()
        .unwrap();
}

/// What the run says that stops, and the one after it that leaves the space as it is.
const STOPPED: &str = "whoever was let in here since can read that once";
const LEFT: &str =
    "Whoever was let in here since can read that. Look with an app at who is in there";

/// Goes there and comes home, changes the space here, and goes there again, where
/// the repo is refused.
fn refused(name: &str) -> Scene {
    let scene = Scene::going(name);
    let own = scene.own();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    for key in ["secret", "letters"] {
        write(&here, &scene.did, &own, key, key, &[]);
    }
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    unwrite(&here, &scene.did, &own, "secret");
    enrol(&here, &own, &[LATER]);

    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.importRepo")
            .then(|| Reply::error(504, "UpstreamTimeout", "Gateway Timeout"))
    });
    let said = scene.leave(&[]).stopped(&["could not be brought to"]);
    says(&said, STOPPED);
    for left in [
        &format!("give --leave-space {own}"),
        "give --without-spaces",
    ] {
        says(&said, left);
    }
    scene.other.straight();
    scene
}

/// Whether whoever was let in here can read there what had been deleted here.
fn is_open_there(scene: &Scene) -> bool {
    let (there, own) = (scene.other.store(), scene.own());
    assert_eq!(active(&there, &scene.did), Some(true));
    let what = notes(&there, &scene.did, &own);
    let let_in = members(&there, &own).is_some_and(|who| who.contains(&LATER.to_owned()));
    let_in && what.contains(&"secret".to_owned())
}

#[test]
fn who_can_read_there_what_was_deleted_here_is_said_where_a_space_is_left_after_all() {
    let scene = refused("let-in-left");
    let said = scene.leave(&["--leave-space", &scene.own()]).done();
    says(&said, LEFT);
    assert!(is_open_there(&scene), "it is said, and not so:\n{said}");
}

#[test]
fn who_can_read_there_what_was_deleted_here_is_said_after_a_move_without_spaces_after_all() {
    let scene = refused("let-in-without");
    let said = scene.leave(&["--without-spaces"]).done();
    says(&said, LEFT);
    assert!(is_open_there(&scene), "it is said, and not so:\n{said}");
}

/// The first of the three ways on that are named, and there is nothing to be told of.
#[test]
fn nobody_can_read_there_what_was_deleted_here_once_the_move_is_run_again() {
    let scene = refused("let-in-again");
    let said = scene.leave(&[]).done();
    assert!(!said.contains(LEFT), "{said}");
    assert!(!is_open_there(&scene), "{said}");
}

/// Nor is there where a space is left from the first.
#[test]
fn nothing_is_said_of_a_space_that_nothing_was_sent_of() {
    let scene = Scene::going("let-in-never");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "letters", "letters", &[]);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    enrol(&scene.here(), &own, &[LATER]);
    let said = scene.leave(&["--leave-space", &own]).done();
    assert!(!said.contains("an earlier run"), "{said}");
}
