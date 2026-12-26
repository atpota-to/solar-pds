//! The last look at what an account has in spaces, which a move in takes once the
//! directory names this server and the account is active here. What it says is so, and
//! whatever keeps it from being taken then is said together with where the move stands
//! and what to do.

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
use review32_home::LIST;
use solarpds_store::{PowerState, Store};

/// Someone on their way here with a space of their own and something written in
/// another's. The first run of the move is done, and both are here.
fn copied(name: &str) -> Scene {
    let scene = Scene::coming(name);
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "one", "x", &[]);
    write(&there, &scene.did, &far, "two", "x", &[]);
    scene.copy().done();
    scene
}

/// Has the old server do this with every request once the directory has taken the
/// operation, which is when the last look begins.
fn in_the_last_look(scene: &Scene, mut then: impl FnMut(&Req) -> Option<Reply> + Send + 'static) {
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    let moves = directory.log(&did).len();
    scene.other.twist(move |req| {
        if directory.log(&did).len() > moves {
            then(req)
        } else {
            None
        }
    });
}

/// The old server cannot give one space just then. It was copied, and the run found
/// it the same a moment earlier, so it is not said to be missing.
#[test]
fn a_space_that_is_here_is_not_said_to_be_missing() {
    let scene = copied("not-missing");
    let own = scene.own();
    let asked = own.clone();
    in_the_last_look(&scene, move |req| {
        (req.asked("space") == asked)
            .then(|| Reply::error(500, "InternalServerError", "Internal Server Error"))
    });
    let said = scene.finish().done();
    says(
        &said,
        &format!(
            "the PLC directory names https://here.test for {} now",
            scene.did
        ),
    );
    says(
        &said,
        &format!("If anything was changed there since, it may not have come along: {own}"),
    );
    let here = scene.here();
    assert_eq!(members(&here, &own).unwrap(), [FAR], "{said}");
    assert_eq!(notes(&here, &scene.did, &own), ["one"], "{said}");
    let untrue = said
        .lines()
        .find(|line| line.contains("is not here") && line.contains(&own));
    assert_eq!(untrue, None, "all of it is here, as it is there");
}

/// Writes are closed here while the last look is on, as they are when the power
/// goes. The identity names this server by then, and the account is active here. What the
/// last look would have brought is only there: so the old server is not told yet, and the
/// owner is told that, and how to go on.
#[test]
fn what_stops_the_last_look_is_said_with_what_to_do() {
    let scene = copied("closed");
    let here = scene.dir.file("here.db");
    in_the_last_look(&scene, move |req| {
        if req.nsid == LIST {
            let store = Store::open_existing(&here).unwrap();
            store
                .set_power(PowerState::WindingDown, None, now())
                .unwrap();
        }
        None
    });
    let ran = scene.finish();
    assert!(!ran.ok, "{}", ran.said);
    assert_eq!(scene.directory.endpoint(&scene.did), "https://here.test");
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
    let last = ran.said.lines().last().unwrap_or_default();
    assert!(
        last.contains("https://here.test") && last.contains("run this same command again"),
        "the identity names this server, the last look was not taken, and all that is said of \
         it is:\n{}",
        ran.said
    );
}

/// The same, and then the writes are open again: the same command once more takes the last
/// look and finishes the move, with nothing lost.
#[test]
fn a_move_that_was_stopped_in_the_last_look_is_finished_by_the_same_command() {
    let scene = copied("opened");
    let here = scene.dir.file("here.db");
    in_the_last_look(&scene, move |req| {
        if req.nsid == LIST {
            let store = Store::open_existing(&here).unwrap();
            store
                .set_power(PowerState::WindingDown, None, now())
                .unwrap();
        }
        None
    });
    assert!(!scene.finish().ok);
    scene.other.straight();
    let far = scene.far();
    write(&scene.other.store(), &scene.did, &far, "three", "x", &[]);
    let here = scene.here();
    here.set_power(PowerState::Awake, None, now()).unwrap();
    let said = scene.finish().done();
    assert_eq!(active(&here, &scene.did), Some(true), "{said}");
    assert_eq!(notes(&here, &scene.did, &scene.own()), ["one"], "{said}");
    let has = notes(&here, &scene.did, &far);
    assert_eq!(has, ["three", "two"], "{said}");
    assert_eq!(active(&scene.other.store(), &scene.did), Some(false));
}

/// Nothing but the store itself may keep the account from being active here once its
/// identity leads here, and what the store has of a space is not that.
#[test]
fn a_last_look_that_fails_does_not_keep_the_account_from_becoming_active() {
    let scene = copied("ill");
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    let moves = directory.log(&did).len();
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            directory.take(&did, solarpds_drisl::from_json(&req.body).unwrap());
        }
        (directory.log(&did).len() > moves)
            .then(|| Reply::error(500, "InternalServerError", "Internal Server Error"))
    });
    scene.finish().stopped(&["run this same command again"]);
    scene.directory.straight();
    let db = rusqlite::Connection::open(scene.dir.file("here.db")).unwrap();
    assert_ne!(
        db.execute("UPDATE same_at SET here = x'00'", []).unwrap(),
        0
    );
    let said = scene.finish().done();
    says(&said, "already: finishing the move");
    says(&said, "was not all looked at once more");
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{said}");
}
