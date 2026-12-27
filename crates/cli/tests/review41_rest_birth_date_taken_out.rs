//! Review of the birth date on a move, by what is done after it was taken out or changed
//! here with `solarpds birth-date` between two runs of `move-in`.
//!
//! `docs/identity.md` says that a birth date that is here stays if none comes, that one
//! that comes takes its place, that the run says either, and that one that was given here
//! or taken out is a change like any other. `bring_preferences` in
//! `crates/cli/src/moving/posts.rs` said it only where one was here still:
//!
//! - One that was taken out here was brought back by the next first run, with no word. It
//!   is brought back still, as a first run takes what is there, and that is said now.
//! - Where one was given in the place of the one that came, and the first run is made
//!   again with an app password, the list without a date is noted as the one that both
//!   had. That server never had such a list. So the end of the move says that they were
//!   not brought again, and the way back asks about them, though nothing was changed
//!   there. That is so still, and the document says that it can ask: the date given here
//!   stays, and nothing is lost unasked. To close it the store would have to keep a
//!   second digest beside the one it has.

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
use serde_json::{Value as Json, json};
use solarpds_store::Store;

const DETAILS: &str = "app.bsky.actor.defs#personalDetailsPref";
const THEIRS: &str = "1990-05-17T00:00:00.000Z";

fn setting() -> Json {
    json!({"$type": "app.bsky.actor.defs#adultContentPref", "enabled": false})
}

/// Keeps a setting and a birth date for whoever moves, in one of the two stores.
fn keep(store: &Store, did: &str) {
    let list = json!([setting(), {"$type": DETAILS, "birthDate": THEIRS}]);
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(list.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    let who = store.account(did).unwrap().unwrap();
    store.set_preferences(&who, &bytes).unwrap();
}

/// Whoever moves was here with a setting and a birth date, went to the other server with
/// them, and is on the way back: the first run is made.
fn coming_back(name: &str) -> Scene {
    let scene = Scene::going(name);
    keep(&scene.here(), &scene.did);
    scene.leave(&[]).done();
    let there = kept(&scene.other.store(), &scene.did);
    assert_eq!(there.as_deref(), Some(THEIRS));
    scene.copy().done();
    scene
}

/// The birth date that a store keeps, as it is written there.
fn kept(store: &Store, did: &str) -> Option<String> {
    let who = store.account(did).unwrap().unwrap();
    let mut out = Vec::new();
    solarpds_drisl::to_json(&store.preferences(&who).unwrap()?, &mut out).unwrap();
    let list: Json = serde_json::from_slice(&out).unwrap();
    let mut all = list.as_array().unwrap().iter();
    let date = all.find(|one| one["$type"] == DETAILS)?;
    Some(date["birthDate"].as_str().unwrap().to_owned())
}

fn birth_date(scene: &Scene, date: &str) {
    let args = vec!["birth-date", "here.db", scene.did.as_str(), date];
    scene.run(args, &[]).done();
}

#[test]
fn a_date_that_was_taken_out_here_does_not_come_back_without_a_word() {
    let scene = Scene::coming("r41-date-taken-out");
    keep(&scene.other.store(), &scene.did);
    scene.copy().done();
    assert_eq!(kept(&scene.here(), &scene.did).as_deref(), Some(THEIRS));
    birth_date(&scene, "remove");
    assert_eq!(kept(&scene.here(), &scene.did), None);
    // The code of a move does not last, so the first run is made again.
    let said = scene.copy().done();
    assert!(
        kept(&scene.here(), &scene.did).is_none() || said.contains("birth date"),
        "the birth date that was taken out is here again, and nobody was told:\n{said}"
    );
}

/// A list with nothing else in it is one that was kept here too.
#[test]
fn nor_does_one_that_was_all_that_was_kept() {
    let scene = Scene::coming("r41-only-a-date");
    let store = scene.other.store();
    let who = store.account(&scene.did).unwrap().unwrap();
    let list = json!([{"$type": DETAILS, "birthDate": THEIRS}]).to_string();
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(list.as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    store.set_preferences(&who, &bytes).unwrap();
    // The first time there is nothing here to speak of.
    let said = scene.copy().done();
    assert!(!said.contains("birth date"), "{said}");
    birth_date(&scene, "remove");
    let said = scene.copy().done();
    assert_eq!(kept(&scene.here(), &scene.did).as_deref(), Some(THEIRS));
    assert!(said.contains("birth date"), "{said}");
}

/// Another date is given here after the first run, that run is made again with an app
/// password, as the reference answers one, and the move is ended. Gives what the end said.
fn ended_after_a_date_was_not_shown(scene: &Scene) -> String {
    birth_date(scene, "2001-02-03");
    scene.other.twist(|req| {
        (req.nsid == "app.bsky.actor.getPreferences")
            .then(|| Reply::json(&json!({"preferences": [setting()]})))
    });
    scene.copy().done();
    scene.other.straight();
    let said = scene.finish().done();
    let given = Some("2001-02-03T00:00:00.000Z");
    assert_eq!(kept(&scene.here(), &scene.did).as_deref(), given);
    said
}

#[test]
fn they_are_said_not_to_have_been_brought_though_only_the_date_here_was_changed() {
    let scene = coming_back("r41-date-not-shown");
    let said = ended_after_a_date_was_not_shown(&scene);
    assert!(
        said.contains("not brought once more") && said.contains("those here stay"),
        "{said}"
    );
}

#[test]
fn a_date_given_here_goes_back_once_asked_about_if_the_other_was_not_shown() {
    let scene = coming_back("r41-date-goes-back");
    ended_after_a_date_was_not_shown(&scene);
    scene
        .leave(&[])
        .stopped(&["give --replace-preferences", "Nothing was changed"]);
    scene.leave(&["--replace-preferences"]).done();
    let there = kept(&scene.other.store(), &scene.did);
    assert_eq!(there.as_deref(), Some("2001-02-03T00:00:00.000Z"));
}

/// What does hold: taken out after the last first run, it stays out to the end of the move,
/// and is taken out there as well when the account goes back, without a question.
#[test]
fn a_date_that_was_taken_out_before_the_end_stays_out_and_goes_out_there() {
    let scene = coming_back("r41-date-stays-out");
    birth_date(&scene, "remove");
    let said = scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(kept(&scene.here(), &scene.did), None);
    assert!(!said.contains("not brought"), "{said}");
    scene.leave(&[]).done();
    assert_eq!(kept(&scene.other.store(), &scene.did), None);
}
