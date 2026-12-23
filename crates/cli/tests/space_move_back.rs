//! Going to a server where the account has been before, and may have left
//! something of its spaces: `move-out` looks at what is there before it changes
//! anything, and does what the account's owner says.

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
use review32_home::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// Everything a store has of spaces, and whether the account is active there.
fn all_of(scene: &Scene, store: &std::path::Path) -> Vec<String> {
    let conn = rusqlite::Connection::open(store).unwrap();
    let mut names = conn
        .prepare(
            "SELECT name FROM sqlite_schema WHERE type = 'table'
             AND (name LIKE 'space%' OR name = 'same_at')",
        )
        .unwrap();
    let names: Vec<String> = names
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = Vec::new();
    for name in names {
        let mut rows = conn.prepare(&format!("SELECT * FROM {name}")).unwrap();
        let columns = rows.column_count();
        let mut rows = rows.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let values: Vec<_> = (0..columns)
                .map(|n| format!("{:?}", row.get_ref(n).unwrap()))
                .collect();
            out.push(format!("{name}: {values:?}"));
        }
    }
    let store = solarpds_store::Store::open_existing(store).unwrap();
    out.push(format!("active: {:?}", active(&store, &scene.did)));
    out
}

impl Scene {
    fn at_both(&self) -> [Vec<String>; 2] {
        [
            all_of(self, &self.dir.file("here.db")),
            all_of(self, &self.other.db),
        ]
    }
}

/// Somebody who came here and left her spaces where they were, with letters in
/// them, and has made others of the same names here.
fn both_have_something(name: &str) -> Scene {
    let scene = Scene::coming(name);
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR, &scene.stays], false);
    for uri in [&own, &far] {
        write(&there, &scene.did, uri, "letters", "years of them", &[]);
    }
    drop(there);
    scene.run(scene.in_args(), &["--without-spaces"]).done();
    let last = [&["--without-spaces"][..], &TOKEN].concat();
    scene.run(scene.in_args(), &last).done();
    let here = scene.here();
    found(&here, &scene.did, &own, &[], false);
    for uri in [&own, &far] {
        write(&here, &scene.did, uri, "new", "one line", &[b"a picture"]);
    }
    scene
}

/// What there is of a space at a server.
fn has(scene: &Scene, store: &solarpds_store::Store, uri: &str) -> (Option<usize>, Vec<String>) {
    (
        members(store, uri).map(|all| all.len()),
        notes(store, &scene.did, uri),
    )
}

#[test]
fn whoever_goes_back_is_asked_first_and_each_answer_is_kept_to() {
    let scene = both_have_something("asked");
    let (own, far, other) = (scene.own(), scene.far(), &scene.other.url);
    let before = scene.at_both();
    // As often as it is asked, and nothing at all is changed.
    for _ in 0..2 {
        let said = scene.leave(&[]).stopped(&[
            &format!("2 of {}'s spaces have something at {other}", scene.did),
            &format!("{own}: here there are 1 records in it, at revision "),
            ", and 0 members; ",
            &format!("{other} has a repo in it at revision "),
            &format!("Give --replace-space {own} to have what is here take the place"),
            &format!("--leave-space {own} to leave both as they are"),
            &format!("{far}: here there are 1 records in it"),
            &format!("Give --replace-space {far} to have "),
            &format!("--leave-space {far} to leave both"),
            "Nothing was changed at either server",
            "is as it was",
        ]);
        assert!(!said.contains("is deactivated here while it moves"));
        assert_eq!(scene.at_both(), before);
        assert_eq!(scene.other.asked("com.atproto.repo.importRepo"), 0);
    }
    // One answer is not the other's.
    let said = scene
        .leave(&["--replace-space", &far])
        .stopped(&[&format!("--replace-space {own} to have ")]);
    assert!(!said.contains(&format!("{far}:")), "{said}");
    assert_eq!(scene.at_both(), before);

    let own_there = has(&scene, &scene.other.store(), &own);
    let said = scene
        .leave(&["--replace-space", &far, "--leave-space", &own])
        .done();
    says(
        &said,
        &format!("{own} is left at {other}, as --leave-space asks"),
    );
    let there = scene.other.store();
    assert_eq!(has(&scene, &there, &own), own_there);
    assert_eq!(notes(&there, &scene.did, &far), ["new"]);
    assert_eq!(active(&there, &scene.did), Some(true));
    // And here it is what it was: nobody was told that it went.
    assert_eq!(
        has(&scene, &scene.here(), &own),
        (Some(0), vec!["new".into()])
    );
    says(
        &said,
        &format!("has here in {own} is nowhere else as it is here"),
    );
}

#[test]
fn what_is_here_takes_the_place_of_what_is_there_if_that_is_asked_for() {
    let scene = both_have_something("replaced");
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    let was = [&own, &far].map(|uri| has(&scene, &here, uri));
    drop(here);
    scene
        .leave(&["--replace-space", &own, "--replace-space", &far])
        .done();
    let there = scene.other.store();
    assert_eq!([&own, &far].map(|uri| has(&scene, &there, uri)), was);
    let who = there.account(&scene.did).unwrap().unwrap();
    let mut missing = 0;
    there
        .space_missing_blobs(&who, &mut |_, _| missing += 1)
        .unwrap();
    assert_eq!(missing, 0);
    // It is let go of here, and whoever comes home from there has it again.
    assert_eq!(members(&scene.here(), &own), None);
    scene.copy().done();
    scene.finish().done();
    let here = scene.here();
    assert_eq!([&own, &far].map(|uri| has(&scene, &here, uri)), was);
}

/// A run that was told to replace something can be killed at any request, and the
/// same command does the rest.
#[test]
fn a_move_that_replaces_something_can_be_stopped_anywhere_and_given_again() {
    for stop in 0.. {
        let scene = both_have_something(&format!("replaced-{stop}"));
        let (own, far) = (scene.own(), scene.far());
        let words = ["--replace-space", &own, "--leave-space", &far];
        let left = has(&scene, &scene.other.store(), &far);
        let here = has(&scene, &scene.here(), &own);
        let (mut asked, stopped) = (0, std::sync::Arc::new(AtomicBool::new(false)));
        let told = stopped.clone();
        // The first of these is the look, and each after it changes something.
        scene.other.twist(move |req| {
            if req.method != "POST" || req.nsid.ends_with("createSession") {
                return None;
            }
            asked += 1;
            (asked > stop).then(|| {
                told.store(true, Ordering::SeqCst);
                Reply::error(503, "NotNow", "not now")
            })
        });
        let ran = scene.leave(&words);
        scene.other.straight();
        if !stopped.load(Ordering::SeqCst) {
            ran.done();
            assert!(stop > 3, "only {stop} requests");
            break;
        }
        assert!(!ran.ok, "{}", ran.said);
        scene.leave(&words).done();
        let there = scene.other.store();
        assert_eq!(has(&scene, &there, &own), here, "stopped at {stop}");
        assert_eq!(has(&scene, &there, &far), left, "stopped at {stop}");
    }
}

/// What has changed there alone since it was the same here is left there, and
/// nothing is asked: what is here of it is what went before.
#[test]
fn what_only_the_other_server_has_changed_since_is_left_there_by_name() {
    let scene = Scene::going("only-there");
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    for uri in [&own, &far] {
        write(&here, &scene.did, uri, "first", "x", &[]);
    }
    drop(here);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    // She goes, and writes there, and comes home without it.
    scene.leave(&[]).done();
    let there = scene.other.store();
    for uri in [&own, &far] {
        write(&there, &scene.did, uri, "letters", "years of them", &[]);
    }
    enrol(&there, &own, &[&scene.stays]);
    drop(there);
    let words = ["--leave-space", &far];
    scene.run(scene.in_args(), &words).done();
    scene
        .run(scene.in_args(), &[&words[..], &TOKEN].concat())
        .done();
    let own_here = has(&scene, &scene.here(), &own);
    let there = has(&scene, &scene.other.store(), &far);
    let said = scene.leave(&[]).done();
    says(
        &said,
        &format!("{far} is left as it is at {}", scene.other.url),
    );
    assert_eq!(has(&scene, &scene.other.store(), &far), there);
    assert_eq!(has(&scene, &scene.other.store(), &own), own_here);
}

/// Deleted here, and written in there since: which of the two is to be is not
/// for the program to say.
#[test]
fn a_space_that_was_deleted_here_is_deleted_there_only_if_nothing_became_of_it() {
    let scene = Scene::going("deleted-here");
    let own = scene.own();
    let (quiet, busy) = (room(&scene.did, "quiet"), room(&scene.did, "busy"));
    let here = scene.here();
    for uri in [&own, &quiet, &busy] {
        found(&here, &scene.did, uri, &[FAR], false);
        write(&here, &scene.did, uri, "first", "x", &[]);
    }
    drop(here);
    scene.leave(&[]).done();
    scene.copy().done();
    scene.finish().done();
    // She deletes two of them here, and somebody takes them up again there.
    let here = scene.here();
    for uri in [&quiet, &busy] {
        let hosted = here.hosted_space(space(uri)).unwrap().unwrap();
        here.space_delete(&hosted, now()).unwrap();
    }
    drop(here);
    while_active(&scene.other.store(), &scene.did, || {
        write(&scene.other.store(), &scene.did, &busy, "letters", "x", &[]);
    });
    let before = scene.at_both();
    let said = scene.leave(&[]).stopped(&[
        &format!("{busy}: {} has deleted it here", scene.did),
        &format!("Give --replace-space {busy} to have it deleted there too"),
    ]);
    assert!(!said.contains(&format!("--replace-space {quiet}")));
    assert_eq!(scene.at_both(), before);
    scene.leave(&["--leave-space", &busy]).done();
    let there = scene.other.store();
    assert_eq!(members(&there, &quiet), None);
    assert_eq!(notes(&there, &scene.did, &busy), ["first", "letters"]);
}

#[test]
fn a_space_that_was_deleted_here_is_deleted_there_if_that_is_asked_for() {
    let scene = Scene::going("deleted-too");
    let own = scene.own();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    drop(here);
    // Another tool has the account there, with a space of the same name.
    moved_by_another_tool(&scene, &home(&scene), &scene.other);
    found(&scene.other.store(), &scene.did, &own, &[FAR], false);
    moved_by_another_tool(&scene, &scene.other, &home(&scene));
    scene.leave(&[]).stopped(&["has deleted it here"]);
    let said = scene.leave(&["--replace-space", &own]).done();
    says(
        &said,
        &format!("{own} was deleted here, and is deleted there too"),
    );
    assert_eq!(members(&scene.other.store(), &own), None);
}

/// This server as another one, for a tool that is not this program.
fn home(scene: &Scene) -> Pds {
    let mut here = scene.other.clone();
    here.url = "https://here.test".into();
    here.db = scene.dir.file("here.db");
    here
}

/// Many of them are named, and three told of at length.
#[test]
fn of_many_that_are_asked_about_the_first_are_told_of_at_length() {
    let scene = both_have_something("many");
    let more: Vec<String> = (0..5).map(|n| room(FAR, &format!("more{n}"))).collect();
    for uri in &more {
        write(&scene.here(), &scene.did, uri, "here", "x", &[]);
        while_active(&scene.other.store(), &scene.did, || {
            write(&scene.other.store(), &scene.did, uri, "there", "x", &[]);
        });
    }
    let said = scene
        .leave(&[])
        .stopped(&[&format!("7 of {}'s spaces have something", scene.did)]);
    assert_eq!(said.matches(" to have what is here").count(), 3, "{said}");
    says(&said, "and 4 more");
}

/// What cannot be meant is refused before anybody is asked anything.
#[test]
fn words_for_going_that_contradict_each_other_are_refused() {
    let scene = Scene::going("contradict");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    let before = scene.at_both();
    let words: [&[&str]; 6] = [
        &["--without-spaces", "--let-go", &own],
        &["--without-spaces", "--replace-space", &own],
        &["--replace-space", &own, "--leave-space", &own],
        &["--leave-space", &own, "--let-go", &own],
        &["--leave-space", "own"],
        &["--replace-space", ""],
    ];
    for more in words {
        let ran = scene.leave(more);
        assert!(!ran.ok, "{more:?}: {}", ran.said);
        assert_eq!(scene.at_both(), before, "{more:?}");
        let asked = scene.other.asked("com.atproto.server.describeServer");
        assert_eq!(asked, 0, "{more:?}");
    }
    // A name that neither server knows is not one that was meant.
    let unknown = room(FAR, "unknown");
    for flag in ["--leave-space", "--replace-space"] {
        scene
            .leave(&[flag, &unknown])
            .stopped(&[&format!("nothing is known of {unknown}")]);
        assert_eq!(active(&scene.here(), &scene.did), Some(true));
        assert_eq!(scene.at_both()[0], before[0]);
    }
    // One says the same twice.
    scene
        .leave(&["--without-spaces", "--leave-space", &own])
        .done();
}

/// Deletes all that the account wrote in a space, which stays.
fn empty(scene: &Scene, store: &solarpds_store::Store, uri: &str) {
    let who = store.account(&scene.did).unwrap().unwrap();
    store
        .space_clear(&who, space(uri), &|_| true, now())
        .unwrap()
        .unwrap();
}

/// A space with nothing in it looks as one does whose settings alone have been
/// sent. One that the account emptied there is not filled again.
#[test]
fn a_space_that_was_emptied_there_is_not_taken_for_one_that_is_half_sent() {
    let scene = Scene::going("emptied-there");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "first", "x", &[]);
    scene.leave(&[]).done();
    // The copy that a first run makes is the same as there, and is old by the time
    // that the move is made without it.
    scene.copy().done();
    empty(&scene, &scene.other.store(), &own);
    let last = [&["--without-spaces"], &TOKEN[..]].concat();
    scene.run(scene.in_args(), &last).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["first"]);
    let said = scene.leave(&[]).done();
    assert!(
        said.contains(&format!("{own} is left as it is at")),
        "{said}"
    );
    let there = scene.other.store();
    assert_eq!(notes(&there, &scene.did, &own), [""; 0]);
    assert_eq!(members(&there, &own), Some(vec![FAR.to_owned()]));
}

/// One whose settings have been sent, and then the move was cut off, goes along
/// without a question, whatever was done with it here before the next run.
#[test]
fn a_space_that_is_half_sent_is_sent_whole_by_the_next_run() {
    for (shown, then) in [
        (false, ""),
        (true, ""),
        (false, "writes"),
        (true, "deletes"),
    ] {
        let scene = Scene::going(&format!("half-sent-{shown}-{then}"));
        let own = scene.own();
        found(&scene.here(), &scene.did, &own, &[FAR], shown);
        write(&scene.here(), &scene.did, &own, "first", "x", &[]);
        scene.other.twist(|req| {
            (req.nsid == "com.atproto.space.importRepo").then(|| Reply::error(503, "NotNow", "no"))
        });
        scene.leave(&[]).stopped(&[&own, "is active here again"]);
        scene.other.straight();
        assert!(members(&scene.other.store(), &own).is_some());
        assert_eq!(notes(&scene.other.store(), &scene.did, &own), [""; 0]);
        let here = scene.here();
        match then {
            "writes" => write(&here, &scene.did, &own, "second", "x", &[]),
            "deletes" => {
                let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
                here.space_delete(&hosted, now()).unwrap();
            }
            _ => {}
        }
        let expected = (members(&here, &own), notes(&here, &scene.did, &own));
        drop(here);
        scene.leave(&[]).done();
        let there = scene.other.store();
        let found = (members(&there, &own), notes(&there, &scene.did, &own));
        assert_eq!(found, expected, "{shown} {then}");
    }
}

/// Nor is it let go of here, for what was written in it is nowhere else.
#[test]
fn a_space_that_is_half_sent_and_then_left_is_not_let_go_of() {
    let scene = Scene::going("half-sent-left");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "first", "x", &[]);
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.importRepo").then(|| Reply::error(503, "NotNow", "no"))
    });
    scene.leave(&[]).stopped(&[&own]);
    scene.other.straight();
    scene.leave(&["--leave-space", &own]).done();
    // The same command without that has only the end of the move to do.
    let lacks = format!("does not have {}'s repo in it", scene.did);
    scene
        .leave(&[])
        .stopped(&["have not been let go of", &own, &lacks]);
    let here = scene.here();
    assert_eq!(members(&here, &own), Some(vec![FAR.to_owned()]));
    assert_eq!(notes(&here, &scene.did, &own), ["first"]);
}
