//! The policy and the members of a space come before the repo in it. If the repo
//! does not come then, and the space is left where it is after all, who is let in
//! there now has here what was written for others. `--leave-space` says that
//! what is here of it stays as it is.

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
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::RepoPath;

/// Who is let in at the other server, once what was not for them is deleted.
const LATER: &str = "did:plc:laterlaterlaterlaterlate";

/// Deletes one note of the account's at a server.
fn unwrite(store: &solarpds_store::Store, did: &str, uri: &str, key: &str) {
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

/// Somebody who went to the other server with a space of her own, has taken a
/// note out of it there, and has let somebody in since. The other server does not
/// give her repo in it when she comes home, and the first run says what to do.
fn cannot_be_copied(name: &str) -> (Scene, String) {
    let scene = Scene::going(name);
    let own = scene.own();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    for key in ["secret", "letters"] {
        write(&here, &scene.did, &own, key, key, &[]);
    }
    drop(here);
    scene.leave(&[]).done();
    let there = scene.other.store();
    unwrite(&there, &scene.did, &own, "secret");
    enrol(&there, &own, &[LATER]);
    drop(there);
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.getRepo")
            .then(|| Reply::error(500, "InternalServerError", "Internal Server Error"))
    });
    let said = scene.copy().stopped(&[
        &format!("{own} was not copied"),
        "give --leave-space <space> for one that is to stay there, or --without-spaces",
    ]);
    (scene, said)
}

/// Finishes the move with these words, and holds that whoever was let in at the
/// other server has nothing here that they were never to read.
#[track_caller]
fn nobody_new_reads_the_old(scene: &Scene, words: &[&str], first: &str) {
    let own = scene.own();
    let mut said = scene.run(scene.in_args(), words).done();
    let last = [words, &["--token", "12345-ABCDE"]].concat();
    said += &scene.run(scene.in_args(), &last).done();
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true));
    let (who, what) = (members(&here, &own), notes(&here, &scene.did, &own));
    let let_in = who.is_some_and(|who| who.contains(&LATER.to_owned()));
    assert!(
        !(let_in && what.contains(&"secret".to_owned())),
        "{LATER} is let in to {own} here, which has {what:?} in it, and was let in at the other \
         server only once \"secret\" was deleted there:\n{first}\n── and then:\n{said}"
    );
}

#[test]
fn a_space_that_is_left_after_all_does_not_let_in_who_was_let_in_there() {
    let (scene, first) = cannot_be_copied("settings-first-left");
    let own = scene.own();
    nobody_new_reads_the_old(&scene, &["--leave-space", &own], &first);
}

#[test]
fn a_move_without_spaces_after_all_does_not_let_in_who_was_let_in_there() {
    let (scene, first) = cannot_be_copied("settings-first-without");
    nobody_new_reads_the_old(&scene, &["--without-spaces"], &first);
}

/// What is here as it was when she left is let go of: it is not live here again
/// until the space is here as it is there.
#[test]
fn a_space_that_could_not_be_copied_is_not_half_here() {
    let (scene, first) = cannot_be_copied("settings-first-half");
    let own = scene.own();
    let said = scene.run(scene.in_args(), &["--leave-space", &own]).done();
    says(&said, "what is here of it stays as it is");
    assert_eq!(
        members(&scene.here(), &own),
        None,
        "it was let go of here before, and is live now with the members of the other server:\n\
         {first}\n── and then:\n{said}"
    );
}

/// Where both have something of it, and what is there was to take the place of
/// what is here, and then was not: what is here was never in the other's space.
#[test]
fn one_that_was_not_replaced_after_all_keeps_its_own_members() {
    let scene = Scene::coming("settings-first-replaced");
    let own = scene.own();
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[LATER], false);
    write(&there, &scene.did, &own, "theirs", "x", &[]);
    drop(there);
    let without = ["--without-spaces"];
    scene.run(scene.in_args(), &without).done();
    let last = ["--without-spaces", "--token", "12345-ABCDE"];
    scene.run(scene.in_args(), &last).done();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    write(&here, &scene.did, &own, "secret", "x", &[]);
    drop(here);
    // She goes back, and leaves both as they are.
    scene.leave(&["--leave-space", &own]).done();
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.getRepo")
            .then(|| Reply::error(500, "InternalServerError", "Internal Server Error"))
    });
    let first = scene
        .run(scene.in_args(), &["--replace-space", &own])
        .stopped(&["was not copied"]);
    let words = ["--leave-space", own.as_str()];
    let said = scene.run(scene.in_args(), &words).done();
    says(&said, "what is here of it stays as it is");
    let here = scene.here();
    assert_eq!(
        (members(&here, &own), notes(&here, &scene.did, &own)),
        (Some(vec![FAR.to_owned()]), vec!["secret".to_owned()]),
        "\n{first}\n── and then:\n{said}"
    );
}
