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
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::RepoPath;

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

/// Takes back a note.
fn take_back(store: &Store, did: &str, uri: &str, key: &str) {
    let who = store.account(did).unwrap().unwrap();
    let path = format!("{NOTE}/{key}");
    let gone = SpaceWrite::Delete {
        path: RepoPath::new(&path).unwrap(),
        or_nothing: false,
    };
    store
        .space_write(&who, space(uri), &[gone], now())
        .unwrap()
        .unwrap();
}

/// The account left its spaces here, wrote one note in one of them at the other
/// server and took it back, and comes home. It is told that the other server has
/// something else of that space, and is offered to have that take the place of
/// what is here. There is nothing there: whoever takes the offer has everything
/// deleted that was ever written in it, and gets nothing.
#[test]
fn a_space_with_nothing_in_it_is_not_said_to_have_something_else() {
    let scene = Scene::going("r33-words-nothing-there");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "one", "years of it", &[]);
    scene.leave(&["--without-spaces"]).done();
    let there = scene.other.store();
    write(&there, &scene.did, &far, "try", "a try", &[]);
    take_back(&there, &scene.did, &far, "try");
    assert!(notes(&there, &scene.did, &far).is_empty());

    let asks = scene.copy();
    assert!(!asks.ok, "nothing is asked: {}", asks.said);
    let args = scene.in_args();
    let taken = scene.run(args, &["--replace-space", &far]).done();
    let left = notes(&scene.here(), &scene.did, &far);
    assert!(
        !asks.said.contains("has something else"),
        "nothing is written there, and it was said:\n{}\nWith what that offers, what is left here \
         is {left:?}:\n{taken}",
        asks.said
    );
    says(
        &asks.said,
        &format!("--replace-space {far} to have what is here deleted"),
    );
}

/// The same of a space of its own, which an app has made there again with other
/// members, and in which the account has written nothing yet.
#[test]
fn a_space_that_was_made_again_and_not_written_in_is_said_to_be_that() {
    let scene = Scene::going("r33-words-made-there");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "years of it", &[]);
    scene.leave(&["--without-spaces"]).done();
    found(&scene.other.store(), &scene.did, &own, &[], false);
    let (did, from) = (&scene.did, &scene.other.url);
    scene.copy().stopped(&[
        &format!(
            "{from} has it with nothing of {did}'s in it, and another policy or other members"
        ),
        &format!("--replace-space {own} to have what {did} wrote in it here deleted"),
        &format!("where nobody can read it once {did} is deactivated there"),
    ]);
    assert_eq!(notes(&scene.here(), did, &own), ["one"]);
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
