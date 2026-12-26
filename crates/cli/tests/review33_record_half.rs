//! A move that stops when only half of a space has gone or come: what the store
//! keeps of it from then on, and what the next move makes of that.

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

const TOKEN: [&str; 2] = ["--token", "12345-ABCDE"];

/// She has another of the same name at each server. She asks for the other
/// server's, which does not give it, and leaves it there after all.
fn asked_for_and_then_left(name: &str) -> (Scene, String) {
    let scene = Scene::coming(name);
    let own = scene.own();
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "theirs", "x", &[]);
    drop(there);
    scene.run(scene.in_args(), &["--without-spaces"]).done();
    let last = [&["--without-spaces"][..], &TOKEN].concat();
    scene.run(scene.in_args(), &last).done();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    write(&here, &scene.did, &own, "only-here", "x", &[]);
    drop(here);
    scene.leave(&["--leave-space", &own]).done();
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.getRepo")
            .then(|| Reply::error(500, "InternalServerError", "Internal Server Error"))
    });
    let mut said = scene
        .run(scene.in_args(), &["--replace-space", &own])
        .stopped(&["was not copied"]);
    scene.other.straight();
    let words = ["--leave-space", own.as_str()];
    said += &scene.run(scene.in_args(), &words).done();
    said += &scene
        .run(scene.in_args(), &[&words[..], &TOKEN].concat())
        .done();
    let here = scene.here();
    assert_eq!(active(&here, &scene.did), Some(true));
    assert_eq!(notes(&here, &scene.did, &own), ["only-here"]);
    (scene, said)
}

/// What is here has never been at the other server, and nobody may say so.
#[test]
fn what_was_not_replaced_after_all_is_not_said_to_have_been_there() {
    let (scene, first) = asked_for_and_then_left("half-asked-out");
    let ran = scene.leave(&[]);
    assert!(
        !ran.said
            .contains("nothing is here of it that has not been there"),
        "\"only-here\" was never at {}:\n{first}\n── and then:\n{}",
        scene.other.url,
        ran.said
    );
}

/// And it is not to go without a question when she comes home again.
#[test]
fn what_was_not_replaced_after_all_is_not_replaced_later_without_a_question() {
    let (scene, first) = asked_for_and_then_left("half-asked-home");
    let own = scene.own();
    let ran = scene.leave(&[]);
    if !ran.ok {
        // It was asked about, which is right.
        return;
    }
    let home = scene.copy();
    let left = [&scene.here(), &scene.other.store()].map(|at| notes(at, &scene.did, &own));
    assert!(
        !home.ok || left.iter().any(|notes| notes.contains(&"only-here".into())),
        "nobody has \"only-here\" any more, {left:?}, and nothing asked:\n{first}\n── and \
         then:\n{}\n── and then:\n{}",
        ran.said,
        home.said
    );
}

/// The repos have gone and a picture has not. The account goes on here meanwhile,
/// and goes later: what is there came from here, and she has nothing to say.
#[test]
fn what_was_sent_before_a_picture_failed_is_known_to_have_come_from_here() {
    let scene = Scene::going("half-pictures");
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    for uri in [&own, &far] {
        write(&here, &scene.did, uri, "first", "x", &[b"a picture"]);
    }
    drop(here);
    // The spaces are sent one after the other, and each picture once.
    for _ in 0..2 {
        let mut of_spaces = 0;
        scene.other.twist(move |req| {
            of_spaces += usize::from(req.nsid == "com.atproto.space.importRepo");
            (of_spaces != 0 && req.nsid == "com.atproto.repo.uploadBlob")
                .then(|| Reply::error(503, "NotNow", "not now"))
        });
        scene
            .leave(&[])
            .stopped(&["Run move-out again to try again"]);
        assert_eq!(active(&scene.here(), &scene.did), Some(true));
        scene.other.straight();
    }
    let there = scene.other.store();
    let sent: Vec<&String> = [&own, &far]
        .into_iter()
        .filter(|uri| notes(&there, &scene.did, uri) == ["first"])
        .collect();
    drop(there);
    assert!(!sent.is_empty(), "nothing had gone by then");
    let here = scene.here();
    for uri in [&own, &far] {
        write(&here, &scene.did, uri, "second", "x", &[]);
    }
    drop(here);
    let ran = scene.leave(&[]);
    assert!(
        ran.ok,
        "{sent:?} had gone there from here, and it is said that it did not:\n{}",
        ran.said
    );
}
