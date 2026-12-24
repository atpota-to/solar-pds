//! What a move asks its owner when both servers have something of a space, read
//! by somebody who has only that to go by. An answer that is wrong loses what was
//! written at one of the two.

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

/// What `move-in` asks of an account that left its spaces here, with so many notes
/// in one, and wrote so many in the same space at the other server.
fn asked(name: &str, here: usize, there: usize) -> String {
    let scene = Scene::going(name);
    let far = scene.far();
    let write_some = |store: &Store, how_many: usize| {
        for n in 0..how_many {
            write(store, &scene.did, &far, &format!("n{n}"), "a note", &[]);
        }
    };
    write_some(&scene.here(), here);
    scene.leave(&["--without-spaces"]).done();
    write_some(&scene.other.store(), there);
    let ran = scene.copy();
    assert!(!ran.ok, "nothing is asked: {}", ran.said);
    let asks = ran
        .said
        .lines()
        .find(|line| line.contains("--replace-space"))
        .unwrap_or_else(|| panic!("nothing is asked: {}", ran.said));
    asks.replace(&scene.did, "<did>")
        .replace(&scene.other.url, "<other>")
}

/// Somebody who wrote a year of notes here and one there is asked, word for word,
/// what somebody is who wrote one here and a year of them there. For one of them
/// `--replace-space` is right, and for the other it loses the year.
#[test]
fn move_in_asks_so_that_it_can_be_answered() {
    let much_here = asked("r33-words-much-here", 30, 1);
    let much_there = asked("r33-words-much-there", 1, 30);
    assert_ne!(
        much_here, much_there,
        "nothing in what is asked tells the two apart"
    );
}

/// `move-out` does name where each side is, by a revision, which nobody reads as a
/// time. `spaces list` gives the time beside it.
#[test]
fn move_out_says_when_each_side_was_last_written_to() {
    let scene = Scene::going("r33-words-when");
    let own = scene.own();
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "one", "a note", &[]);
    found(&scene.here(), &scene.did, &own, &[&scene.stays], true);
    scene.leave(&["--without-spaces"]).done();
    write(&scene.other.store(), &scene.did, &far, "two", "later", &[]);
    let args = scene.in_args();
    scene.run(args, &["--leave-space", &far]).done();
    let more = ["--leave-space", &far, "--token", "12345-ABCDE"];
    scene.run(scene.in_args(), &more).done();

    let ran = scene.leave(&[]);
    assert!(!ran.ok, "nothing is asked: {}", ran.said);
    let args = vec!["spaces", "list", "here.db", &scene.did];
    let list = scene.run(args, &[]).done();
    let revision = list
        .lines()
        .skip_while(|line| !line.contains(&far))
        .find_map(|line| line.split_once("revision "))
        .unwrap()
        .1;
    let (revision, day) = revision.split_once(" of ").unwrap();
    assert!(ran.said.contains(revision), "{revision}: {}", ran.said);
    assert!(
        ran.said.contains(&day[..10]),
        "it is asked by revisions alone, and `spaces list` says that this one is of {day}: {}",
        ran.said
    );
}
