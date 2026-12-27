//! A move that something goes wrong with at each of its requests in turn: the
//! account is active in one place or in none, and running the same command
//! again finishes the move with everything that was in its spaces.
//!
//! What goes wrong is another thing at each request. With `REVIEW32_ALL` set,
//! all of it is tried at every one, which takes some minutes.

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

use mover::Ran;
use review31_moving::Scene;
use review32_leave::*;
use std::sync::Mutex;

/// All that can go wrong, one after the other.
const ILLS: [How; 6] = [
    How::KillBefore,
    How::Late,
    How::KillAfter,
    How::Ill,
    How::Lost,
    How::Expired,
];

/// Which of these are tried at a request.
fn some_of(ways: &[How], at: usize) -> Vec<How> {
    match std::env::var_os("REVIEW32_ALL") {
        Some(_) => ways.to_vec(),
        None => vec![ways[at % ways.len()]],
    }
}

/// Goes through the requests of a run, as many as there are. `run` meddles with
/// one of a move that it has made ready, and sees to what comes of it.
fn at_each(ways: &[How], run: &dyn Fn(usize, How) -> bool) {
    for at in 0.. {
        for how in some_of(ways, at) {
            if !run(at, how) {
                assert!(at > 3, "there was nothing to meddle with");
                return;
            }
        }
    }
}

/// Where it is once a move out is made.
const THERE: Where = Where {
    here: false,
    there: true,
    named_there: true,
};

/// And once a move in is.
const HERE: Where = Where {
    here: true,
    there: false,
    named_there: false,
};

/// What a run says of the account is so.
fn says_what_is_so(ran: &Ran, so: Where, what: &str) {
    assert!(
        so.here || !ran.said.contains("is active here"),
        "{what}: {so:?}\n{}",
        ran.said
    );
    for words in ["is deactivated here", "is inactive here"] {
        assert!(
            !so.here || !ran.said.contains(words),
            "{what}: {so:?}\n{}",
            ran.said
        );
    }
}

#[test]
fn a_first_move_out_ends_well_wherever_it_stops() {
    at_each(&ILLS, &|at, how| {
        let scene = Scene::going(&format!("every-out-{at}-{how:?}"));
        let uris = furnish(&scene, &scene.here());
        let was = had(&scene.here(), &scene.did, &uris);
        let meddler = Meddler::new(at, how);
        let ran = meddled(&scene, &scene.out_args(), &meddler, &|| ());
        let what = format!("{at}, {} {how:?}", meddler.name());
        let so = whereabouts(&scene);
        assert!(!(so.here && so.there), "{what}: {so:?}\n{}", ran.said);
        says_what_is_so(&ran, so, &what);
        let mut operations = 2;
        if !so.named_there {
            // Nothing has gone from here. If the operation was made, it is taken back.
            assert_eq!(had(&scene.here(), &scene.did, &uris), was, "{what}");
            if !so.here {
                let mut close = vec!["move-out", "here.db", &scene.did, "--close"];
                close.extend(["--plc", &scene.directory.url]);
                scene.run(close, &[]).done();
                assert!(whereabouts(&scene).here, "{what}");
                operations = 3;
            }
        }
        let again = scene.leave(&[]);
        assert!(again.ok, "{what}:\n{}", again.said);
        assert_eq!(whereabouts(&scene), THERE, "{what}");
        assert_eq!(had(&scene.other.store(), &scene.did, &uris), was, "{what}");
        assert_eq!(scene.directory.log(&scene.did).len(), operations, "{what}");
        !meddler.name().is_empty()
    });
}

/// A run that finds the account as one left it that was killed, before the
/// directory was told or after.
#[test]
fn a_later_move_out_ends_well_wherever_it_stops() {
    let asked = Meddler::new(0, How::Not);
    let scene = Scene::going("every-later");
    furnish(&scene, &scene.here());
    meddled(&scene, &scene.out_args(), &asked, &|| ()).done();
    let asked = asked.asked.lock().unwrap().clone();
    let last = |name: &str| asked.iter().rposition(|asked| asked == name).unwrap();
    for (first, name) in [
        (last("repo.importRepo"), "before"),
        (last("POST directory"), "after"),
    ] {
        at_each(&ILLS, &|at, how| {
            let scene = Scene::going(&format!("every-later-{name}-{at}-{how:?}"));
            let uris = furnish(&scene, &scene.here());
            let was = had(&scene.here(), &scene.did, &uris);
            let killed = Meddler::new(first, How::KillAfter);
            meddled(&scene, &scene.out_args(), &killed, &|| ());
            assert_eq!(whereabouts(&scene).named_there, name == "after");
            let meddler = Meddler::new(at, how);
            let ran = meddled(&scene, &scene.out_args(), &meddler, &|| ());
            let what = format!("{name}, {at}, {} {how:?}", meddler.name());
            let so = whereabouts(&scene);
            assert!(!(so.here && so.there), "{what}: {so:?}\n{}", ran.said);
            assert!(!so.here || name == "before", "{what}:\n{}", ran.said);
            says_what_is_so(&ran, so, &what);
            let again = scene.leave(&[]);
            assert!(again.ok, "{what}:\n{}", again.said);
            assert_eq!(whereabouts(&scene), THERE, "{what}");
            assert_eq!(had(&scene.other.store(), &scene.did, &uris), was, "{what}");
            assert_eq!(scene.directory.log(&scene.did).len(), 2, "{what}");
            !meddler.name().is_empty()
        });
    }
}

/// Finishes a move in, from wherever it is.
fn finish_in(scene: &Scene, what: &str) {
    // It says itself if there is nothing to copy any more.
    let copied = scene.copy();
    let done = scene.finish();
    assert!(done.ok, "{what}:\n{}{}", copied.said, done.said);
    assert_eq!(whereabouts(scene), HERE, "{what}");
    assert_eq!(scene.directory.log(&scene.did).len(), 2, "{what}");
}

#[test]
fn either_run_of_a_move_in_ends_well_wherever_it_stops() {
    for second in [false, true] {
        at_each(&ILLS, &|at, how| {
            let scene = Scene::coming(&format!("every-in-{second}-{at}-{how:?}"));
            let uris = furnish(&scene, &scene.other.store());
            let was = had(&scene.other.store(), &scene.did, &uris);
            straight(&scene);
            let mut args = scene.in_args();
            if second {
                scene.copy().done();
                args.extend(["--token", "12345-ABCDE"]);
            }
            let meddler = Meddler::new(at, how);
            let ran = meddled(&scene, &args, &meddler, &|| ());
            let what = format!("{second}, {at}, {} {how:?}", meddler.name());
            let so = whereabouts(&scene);
            // The old server is told last of all, and that it was not is said.
            assert!(
                !(so.here && so.there) || ran.said.contains("now, and it is active here"),
                "{what}: {so:?}\n{}",
                ran.said
            );
            assert!(so.here || so.there || !ran.ok, "{what}:\n{}", ran.said);
            finish_in(&scene, &what);
            assert_eq!(had(&scene.here(), &scene.did, &uris), was, "{what}");
            !meddler.name().is_empty()
        });
    }
}

/// A run is stopped as by Ctrl-Z, another goes through meanwhile, and the first
/// goes on, to an answer or to a server that is ill.
#[test]
fn a_run_that_another_goes_past_undoes_nothing() {
    let ways = [How::Overtaken, How::OvertakenIll];
    at_each(&ways, &|at, how| {
        // An account cannot be made twice, and the server here falls over it.
        if at == 3 {
            return true;
        }
        let scene = Scene::going(&format!("beside-out-{at}-{how:?}"));
        let uris = furnish(&scene, &scene.here());
        let was = had(&scene.here(), &scene.did, &uris);
        let meddler = Meddler::new(at, how);
        let between = Mutex::new(None);
        let ran = meddled(&scene, &scene.out_args(), &meddler, &|| {
            *between.lock().unwrap() = Some(scene.leave(&[]));
        });
        let what = format!("{at}, {} {how:?}", meddler.name());
        let between = between.into_inner().unwrap();
        assert!(between.is_none_or(|between| between.ok), "{what}");
        assert_eq!(whereabouts(&scene), THERE, "{what}:\n{}", ran.said);
        says_what_is_so(&ran, THERE, &what);
        scene.leave(&[]).done();
        assert_eq!(had(&scene.other.store(), &scene.did, &uris), was, "{what}");
        assert_eq!(scene.directory.log(&scene.did).len(), 2, "{what}");
        !meddler.name().is_empty()
    });
    at_each(&ways, &|at, how| {
        let scene = Scene::coming(&format!("beside-in-{at}-{how:?}"));
        let uris = furnish(&scene, &scene.other.store());
        let was = had(&scene.other.store(), &scene.did, &uris);
        straight(&scene);
        scene.copy().done();
        let mut args = scene.in_args();
        args.extend(["--token", "12345-ABCDE"]);
        let meddler = Meddler::new(at, how);
        let ran = meddled(&scene, &args, &meddler, &|| {
            scene.finish().done();
        });
        let what = format!("{at}, {} {how:?}", meddler.name());
        assert_eq!(whereabouts(&scene), HERE, "{what}:\n{}", ran.said);
        finish_in(&scene, &what);
        assert_eq!(had(&scene.here(), &scene.did, &uris), was, "{what}");
        !meddler.name().is_empty()
    });
}
