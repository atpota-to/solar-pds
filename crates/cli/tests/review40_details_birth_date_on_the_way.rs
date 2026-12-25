//! Review of the birth date that is kept here, by what is said and done about it.
//!
//! The reference shows a birth date to a session of the main password only. To one of an
//! app password it gives the same preferences without it, with the age that it worked out.
//! `move-in` takes whichever it is given: `bring_preferences` in
//! `crates/cli/src/moving/posts.rs` puts the list there in the place of the one here as
//! long as that is as it came. So where the first run, with the main password, brought
//! the date, and the run that ends the move is made with an app password, the date is
//! taken out here again. Nothing says so, and the age stands still from then on. A first
//! run that is made again does not even look whether what is here was changed: a date that
//! `birth-date` was given in between goes too.
//!
//! And `birth-date` says that none is kept where one is that it cannot read. It goes along
//! with the next move all the same, and an app may have been told another age for it.
//!
//! The first three tests fail for that. The last holds.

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
const AGE: &str = "app.bsky.actor.defs#declaredAgePref";

fn born(at: &str) -> Json {
    json!({"$type": DETAILS, "birthDate": at})
}

fn setting() -> Json {
    json!({"$type": "app.bsky.actor.defs#adultContentPref", "enabled": false})
}

fn worked_out() -> Json {
    json!({"$type": AGE, "isOverAge13": true, "isOverAge16": true, "isOverAge18": true})
}

/// Keeps these for whoever moves, in one of the two stores.
fn keep(store: &Store, did: &str, list: &Json) {
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(list.to_string().as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    let who = store.account(did).unwrap().unwrap();
    store.set_preferences(&who, &bytes).unwrap();
}

/// The birth date that a store keeps, as it is written there.
fn kept(store: &Store, did: &str) -> Option<String> {
    let who = store.account(did).unwrap().unwrap();
    let bytes = store.preferences(&who).unwrap()?;
    let mut out = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut out).unwrap();
    let list: Json = serde_json::from_slice(&out).unwrap();
    let mine = list.as_array().unwrap().iter();
    let mut dates = mine.filter(|p| p["$type"] == DETAILS);
    let date = dates.next()?["birthDate"].as_str().unwrap().to_owned();
    assert!(dates.next().is_none());
    Some(date)
}

/// Has the old server give what the reference gives a session of an app password.
fn hides_the_date(scene: &Scene) {
    scene.other.twist(|req| {
        (req.nsid == "app.bsky.actor.getPreferences")
            .then(|| Reply::json(&json!({"preferences": [setting(), worked_out()]})))
    });
}

#[test]
fn a_birth_date_that_came_stays_when_the_move_ends_with_an_app_password() {
    let scene = Scene::coming("r40-hidden-date");
    let at = "1990-05-17T00:00:00.000Z";
    keep(
        &scene.other.store(),
        &scene.did,
        &json!([setting(), born(at)]),
    );
    scene.copy().done();
    assert_eq!(kept(&scene.here(), &scene.did).as_deref(), Some(at));

    hides_the_date(&scene);
    let said = scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert!(
        kept(&scene.here(), &scene.did).is_some() || said.contains("birth date"),
        "the birth date that was here is gone, and nobody was told:\n{said}"
    );
}

#[test]
fn a_birth_date_that_cannot_be_read_is_not_said_to_be_missing() {
    let scene = Scene::going("r40-unread-date");
    // The reference takes this one, and makes the second of March of it.
    let at = "1990-02-30T00:00:00.000Z";
    keep(&scene.here(), &scene.did, &json!([setting(), born(at)]));
    let args = vec!["birth-date", "here.db", scene.did.as_str()];
    let said = scene.run(args, &[]).done();
    assert_eq!(kept(&scene.here(), &scene.did).as_deref(), Some(at));
    assert!(
        !said.contains("no birth date is kept"),
        "one is, {at}, and it goes along with a move:\n{said}"
    );
}

/// The code of a move comes by email and does not last, so the first run is made again as a
/// matter of course. It takes the list there whole, each time.
#[test]
fn a_birth_date_given_here_stays_when_the_first_run_is_made_again() {
    let scene = Scene::coming("r40-given-date");
    keep(&scene.other.store(), &scene.did, &json!([setting()]));
    scene.copy().done();
    let args = vec!["birth-date", "here.db", scene.did.as_str(), "2001-02-03"];
    scene.run(args, &[]).done();
    let said = scene.copy().done();
    assert!(
        kept(&scene.here(), &scene.did).is_some() || said.contains("birth date"),
        "the birth date that was given here is gone, and nobody was told:\n{said}"
    );
}

/// What does hold: what an app password brought is replaced once the main password shows
/// the date, and a date given here after the last copy outlasts the end of the move,
/// whether that server shows another or none.
#[test]
fn a_birth_date_comes_as_soon_as_it_is_shown_and_one_given_here_stays_at_the_end() {
    for hidden in [false, true] {
        let scene = Scene::coming(&format!("r40-shown-date-{hidden}"));
        let at = "1990-05-17T00:00:00.000Z";
        keep(
            &scene.other.store(),
            &scene.did,
            &json!([setting(), born(at)]),
        );
        hides_the_date(&scene);
        scene.copy().done();
        assert_eq!(kept(&scene.here(), &scene.did), None);
        scene.other.straight();
        scene.copy().done();
        assert_eq!(kept(&scene.here(), &scene.did).as_deref(), Some(at));

        let args = vec!["birth-date", "here.db", scene.did.as_str(), "2001-02-03"];
        scene.run(args, &[]).done();
        if hidden {
            hides_the_date(&scene);
        }
        scene.finish().done();
        assert_eq!(active(&scene.here(), &scene.did), Some(true));
        let given = Some("2001-02-03T00:00:00.000Z");
        assert_eq!(kept(&scene.here(), &scene.did).as_deref(), given);
    }
}
