//! Between three servers, `move-out` asks about a space each time that somebody
//! goes back to one after a stay at another. Whether what it says of the two
//! copies is so, and whether whoever is asked can tell from it which is the
//! later.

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
mod review32_home;

use mover::*;
use review31_moving::Scene;
use review32_home::{TOKEN, in_from, third};

/// Goes to one server and home, to another and home, and back to the first, and
/// writes a line at each stop. Nothing is ever changed where she does not live.
/// This is what the last move says.
fn asked(name: &str) -> String {
    let scene = Scene::going(name);
    let far = scene.far();
    let line = |store: &solarpds_store::Store, key: &str| {
        write(store, &scene.did, &far, key, "a line", &[]);
    };
    line(&scene.here(), "one");
    scene.leave(&[]).done();
    line(&scene.other.store(), "two");
    scene.copy().done();
    scene.finish().done();
    // All that is at the first server is here as well.
    let there = notes(&scene.other.store(), &scene.did, &far);
    assert_eq!(notes(&scene.here(), &scene.did, &far), there);

    let next = third(&scene, "next");
    line(&scene.here(), "three");
    let to_next: Vec<&str> = scene
        .out_args()
        .into_iter()
        .map(|word| {
            if word == scene.other.url {
                next.url.as_str()
            } else {
                word
            }
        })
        .collect();
    scene.run(to_next, &[]).done();
    line(&next.store(), "four");
    scene.run(in_from(&scene, &next), &[]).done();
    scene.run(in_from(&scene, &next), &TOKEN).done();

    assert_eq!(notes(&scene.other.store(), &scene.did, &far), there);
    let ran = scene.leave(&[]);
    assert!(!ran.ok, "it asks: {}", ran.said);
    ran.said
}

#[test]
fn it_does_not_say_that_what_was_all_here_never_was() {
    let said = asked("question-so");
    assert!(
        !said.contains("that did not come from here"),
        "all that is there was here, and most of it was sent from here:\n{said}"
    );
}

#[test]
fn whoever_is_asked_is_told_from_when_each_of_the_two_is() {
    let said = asked("question-when");
    let dates = said.matches("2026-").count() + said.matches("2027-").count();
    assert!(
        dates >= 2,
        "`spaces list` has the day of a revision, and this has the revisions alone:\n{said}"
    );
}
