//! A store is put back to a copy of itself, and each account is seen to by the
//! steps in `docs/power.md` and by what the commands print. An account may have left
//! since the copy was made, or have been away then and come home since, or have gone
//! and come back. Whoever goes by what is printed is to end with the account in use
//! and with the later of what there was.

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

/// Puts by a copy of the store, as `docs/power.md` says to.
fn put_by(scene: &Scene) {
    pasted(
        &scene.dir,
        "solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db",
    )
    .done();
}

/// Puts it back, and does what is printed from then on: the wake, the check, and
/// what the check says is needed after a copy was put back.
fn put_back(scene: &Scene) {
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("rm -f here.db here.db-* && cp copy/here.db .");
    run("solarpds wake here.db");
    let said = run("solarpds spaces check here.db");
    says(&said, "it needs `solarpds spaces renew` as well");
    let said = run("solarpds spaces renew here.db --trust-clock");
    if !said.contains("0 repos in spaces and") {
        says(&said, LATER);
    }
}

/// What `spaces renew` says of what was written elsewhere since the copy was made.
const LATER: &str = "since the copy was made is later than that all the same";

/// What the question says of what is here, where nothing was written since it was
/// copied or renewed.
const RENEWED: &str = "given a new revision by `solarpds spaces renew`: what is in it is from \
                       before that";

/// The days that a question names of what is here and of what is there, in the order
/// in which it says them.
fn days(asked: &str) -> (String, String) {
    let mut days = asked
        .split("at revision ")
        .skip(1)
        .map(|rest| rest.split(' ').nth(2).unwrap().to_owned());
    (days.next().unwrap(), days.next().unwrap())
}

/// Somebody left after the copy was made and wrote more at the new server. The copy is
/// put back, all is done that is said to do, and one day she comes home. What is here is
/// from before the copy, and what is there is later, and the question says that
/// what is here was changed or copied last.
#[test]
fn what_is_from_the_copy_is_not_said_to_be_later_than_what_was_written_since() {
    let scene = Scene::going("r34-owner-left");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    put_by(&scene);
    let copied = solarpds_repo::datetime(now());
    scene.leave(&[]).done();
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "since", &[]);
    put_back(&scene);
    // What `spaces renew` prints comes next.
    pasted(
        &scene.dir,
        &format!("solarpds deactivate here.db {}", scene.did),
    )
    .done();
    scene
        .leave(&[])
        .stopped(&["have not been let go of here", &own]);
    scene.leave(&["--let-go", &own]).done();

    let asked = scene.copy().stopped(&["(last changed or copied there)"]);
    let (here, elsewhere) = days(&asked);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
    assert_eq!(notes(&there, &scene.did, &own), ["one", "two"]);
    assert!(
        here <= copied || !asked.contains("(last changed or copied here)"),
        "nothing was changed or copied here since {copied}, and it is said that something was at \
         {here}, which is after {elsewhere}, when the note that is only there was written:\n{asked}"
    );
}

/// Somebody went to the other server after the copy was made, wrote there and came
/// home. The copy is put back, and she goes there again. The question which of the two
/// is to stay names the day of each. That of what is here is the day on which it was
/// renewed, and it says so: whoever goes by a day only where something was changed on it
/// keeps what was written last.
#[test]
fn whoever_keeps_what_is_said_to_be_the_later_keeps_what_was_written_last() {
    let scene = Scene::going("r34-owner-round");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    put_by(&scene);
    scene.leave(&[]).done();
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "since", &[]);
    scene.copy().done();
    scene.finish().done();
    put_back(&scene);

    let asked = scene.leave(&[]).stopped(&["is to be said first"]);
    let (here, elsewhere) = days(&asked);
    let keep = if here > elsewhere && !asked.contains(RENEWED) {
        "--replace-space"
    } else {
        "--leave-space"
    };
    scene.leave(&[keep, &own]).done();
    let mut left = notes(&there, &scene.did, &own);
    left.extend(notes(&scene.here(), &scene.did, &own));
    assert!(
        left.contains(&"two".to_owned()),
        "what is here is said to be of {here} and what is there of {elsewhere}, and {keep} has \
         the note that was written last be nowhere: {left:?}\n{asked}"
    );
}

/// Somebody was away when the copy was made, and has come home since. Her account is in
/// the copy, as it was when she left, and her identity names this server: she is
/// active nowhere. What `move-in` says to do about it is done as it is printed.
#[test]
fn whoever_was_away_when_the_copy_was_made_is_told_how_to_be_active_again() {
    let scene = away_and_home("r34-owner-away");
    finished_as_printed(&scene);
}

/// The same where the move home was made with a recovery key, which she does not think of
/// by now: her identity still has it afterwards. This was written when the command had to
/// have that key in it to finish anything. It is not to have it any more, since whoever
/// runs it may not be her.
#[test]
fn and_so_is_whoever_came_home_with_a_recovery_key() {
    let key = "did:key:zQ3shhCGUqDKjStzuDxPkTxN6ujddP4RkEKJJouJGRRkaLGbg";
    let scene = away_and_home_with("r34-owner-away-key", &["--recovery-key", key]);
    let said = finished_as_printed(&scene);
    let keys = scene.directory.state(&scene.did).rotation_keys;
    assert_eq!(keys.first().map(String::as_str), Some(key), "{said}");
    assert!(!said.contains(key), "{said}");
}

/// Runs the first half of `move-in`, and then the command that it prints.
#[track_caller]
fn finished_as_printed(scene: &Scene) -> String {
    let said = scene
        .copy()
        .stopped(&["names this server", "with any word for the code"]);
    let line = printed(&said, "solarpds move-in");
    let ran = pasted(&scene.dir, &line);
    assert_eq!(
        active(&scene.here(), &scene.did),
        Some(true),
        "`{line}` is what was printed, and it says: {}\nand before that was said: {said}",
        ran.said
    );
    let (here, own) = (scene.here(), scene.own());
    assert_eq!(notes(&here, &scene.did, &own), ["one", "two"]);
    assert_eq!(active(&scene.other.store(), &scene.did), Some(false));
    said
}

/// The code can be any word. She can get none, since the first run asks for none by now.
#[test]
fn whoever_was_away_when_the_copy_was_made_can_be_active_again_with_any_code() {
    let scene = away_and_home("r34-owner-away-any");
    let said = scene.run(scene.in_args(), &["--token", "x"]).done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{said}");
    let (here, own) = (scene.here(), scene.own());
    assert_eq!(notes(&here, &scene.did, &own), ["one", "two"], "{said}");
}

/// Somebody who left, was away when the copy was made, wrote there and came home, and
/// a store that was put back to that copy.
fn away_and_home(name: &str) -> Scene {
    away_and_home_with(name, &[])
}

/// The same, where both runs of the move home are told this as well.
fn away_and_home_with(name: &str, more: &[&str]) -> Scene {
    let scene = Scene::going(name);
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&[]).done();
    put_by(&scene);
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "there", &[]);
    scene.run(scene.in_args(), more).done();
    let last = [more, &["--token", "12345-ABCDE"]].concat();
    scene.run(scene.in_args(), &last).done();
    put_back(&scene);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert_eq!(active(&there, &scene.did), Some(false));
    assert_eq!(scene.directory.endpoint(&scene.did), "https://here.test");
    scene
}
