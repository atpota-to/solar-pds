//! Somebody goes back to a server that has a space of theirs from before. Since then
//! they have deleted something in it here, and let somebody in after that. The other
//! server takes the policy and the members, and does not take the repo. The run says
//! what to do then: `--leave-space` for that one, or `--without-spaces`. Whoever was
//! let in here is not to read there what was deleted here before they came.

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

/// Goes there and comes home, changes the space here, and goes there again, where
/// the repo is refused. Then the move is made with one of the two that the run names:
/// this flag for the space, or without any.
#[track_caller]
fn refused_and_left(name: &str, left: Option<&str>) {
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
    let words = match left {
        Some(flag) => vec![flag, &own],
        None => vec!["--without-spaces"],
    };
    let first = scene.leave(&[]).stopped(&[
        "could not be brought to",
        &format!("give {}", words.join(" ")),
    ]);
    scene.other.straight();
    let said = scene.leave(&words).done();

    let there = scene.other.store();
    assert_eq!(active(&there, &scene.did), Some(true));
    let (who, what) = (members(&there, &own), notes(&there, &scene.did, &own));
    let let_in = who.is_some_and(|who| who.contains(&LATER.to_owned()));
    assert!(
        !(let_in && what.contains(&"secret".to_owned())),
        "{LATER} is let in to {own} at {}, which has {what:?} in it, and was let in here only \
         once \"secret\" was deleted here:\n{first}\n── and then:\n{said}",
        scene.other.url
    );
}

#[test]
fn a_space_that_is_left_after_all_does_not_let_in_there_who_was_let_in_here() {
    refused_and_left("let-in-left", Some("--leave-space"));
}

#[test]
fn a_move_without_spaces_after_all_does_not_let_in_there_who_was_let_in_here() {
    refused_and_left("let-in-without", None);
}
