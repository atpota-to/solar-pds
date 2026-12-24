//! `move-in` of an account that was here before: what is here of its spaces from
//! that time, what the server it went to has of them now, and which of the two
//! it ends up with.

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
use review32_home::wipe;
use serde_json::json;
use solarpds_store::Store;

const LIST: &str = "com.atproto.space.listSpaces";
const CODE: &str = "com.atproto.identity.requestPlcOperationSignature";
const SIGN: &str = "com.atproto.identity.signPlcOperation";
const TOKEN: [&str; 2] = ["--token", "12345-ABCDE"];

/// What a server says that is ill.
fn ill() -> Reply {
    Reply::error(500, "InternalServerError", "Internal Server Error")
}

/// Someone who left without their spaces, of which there is one of their own
/// here and a repo in another, and an app has begun both anew where they are
/// now. Two people are in their own space here, and nobody is there.
fn begun_anew(name: &str) -> Scene {
    let scene = Scene::going(name);
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR, &scene.stays], false);
    write(&here, &scene.did, &own, "letters", "years of them", &[]);
    write(&here, &scene.did, &far, "letters", "years of them", &[]);
    drop(here);
    scene.leave(&["--without-spaces"]).done();
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[], false);
    write(&there, &scene.did, &own, "new", "one line", &[]);
    write(&there, &scene.did, &far, "new", "one line", &[]);
    scene
}

/// What is here of the two spaces, and who is in the first.
fn is_here(scene: &Scene) -> (Vec<String>, Vec<String>, Option<Vec<String>>) {
    let here = scene.here();
    (
        notes(&here, &scene.did, &scene.own()),
        notes(&here, &scene.did, &scene.far()),
        members(&here, &scene.own()),
    )
}

/// As a server that lets an empty repo go: the account has none in any space.
fn no_repos_there(scene: &Scene) {
    let db = rusqlite::Connection::open(&scene.other.db).unwrap();
    db.execute(
        "DELETE FROM space_repo WHERE account = (SELECT id FROM account WHERE did = ?1)",
        [&scene.did],
    )
    .unwrap();
}

/// The account is here, and nowhere else.
fn is_home(scene: &Scene) {
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(false));
}

// ── What stayed here, and what was begun anew ──

#[test]
fn which_of_two_is_to_be_kept_is_asked_before_a_code_is() {
    let scene = begun_anew("asked");
    let before = is_here(&scene);
    let (own, far) = (scene.own(), scene.far());
    for _ in 0..2 {
        let said = scene.copy().stopped(&[
            &format!("2 of {}'s spaces could not be copied: ", scene.did),
            &own,
            &far,
            &format!("--replace-space {own}"),
            &format!("--leave-space {far}"),
            &format!("solarpds spaces export here.db {} {own} <file>", scene.did),
            "Nothing of it was changed here",
        ]);
        assert!(!said.contains("copied what"), "{said}");
        assert_eq!(is_here(&scene), before);
        assert_eq!(scene.other.asked(CODE), 0, "a code was asked for");
    }
    // What is offered keeps what it says it keeps.
    let args = ["spaces", "export", "here.db", &scene.did, &own, "kept.star"];
    Ran::of(&solarpds(&scene.dir, &args).output().unwrap()).done();
    assert!(scene.dir.file("kept.star").metadata().unwrap().len() > 0);
    // And a second run does not do what the first would not.
    scene.finish().stopped(&[
        "Nothing of it was changed here",
        "Run move-in again without --token",
    ]);
    assert_eq!(is_here(&scene), before);
    assert_eq!(scene.other.asked(SIGN), 0, "something was signed");
}

#[test]
fn what_is_there_takes_the_place_of_what_is_here_if_that_is_asked_for() {
    let scene = begun_anew("replaced");
    let (own, far) = (scene.own(), scene.far());
    let flags = ["--replace-space", &own, "--replace-space", &far];
    scene.run(scene.in_args(), &flags).done();
    let anew = (vec!["new".into()], vec!["new".into()], Some(vec![]));
    assert_eq!(is_here(&scene), anew);
    // From then on it is a copy like any other.
    scene.copy().done();
    scene.finish().done();
    assert_eq!(is_here(&scene), anew);
    is_home(&scene);
}

#[test]
fn a_space_that_is_not_there_can_be_asked_to_go_here_too() {
    let scene = Scene::going("to-go");
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    write(&here, &scene.did, &own, "letters", "years of them", &[]);
    write(&here, &scene.did, &far, "letters", "years of them", &[]);
    drop(here);
    scene.leave(&["--without-spaces"]).done();
    let flags = ["--replace-space", &own, "--replace-space", &far];
    let said = scene.run(scene.in_args(), &flags).done();
    says(&said, &format!("{own} is not at {}", scene.other.url));
    says(&said, &format!("{far}: {} has nothing", scene.other.url));
    scene.finish().done();
    assert_eq!(is_here(&scene), (vec![], vec![], None));
    is_home(&scene);
}

#[test]
fn what_is_here_stays_if_that_is_asked_for_and_the_rest_comes() {
    let scene = begun_anew("left");
    let (own, far) = (scene.own(), scene.far());
    let third = room(&scene.did, "third");
    let there = scene.other.store();
    found(&there, &scene.did, &third, &[&scene.stays], false);
    write(&there, &scene.did, &third, "talk", "only there", &[]);
    drop(there);
    let before = is_here(&scene);
    let flags = ["--leave-space", &own, "--leave-space", &far];
    let said = scene.run(scene.in_args(), &flags).done();
    for space in [&own, &far] {
        says(
            &said,
            &format!(
                "{space} is left at {}, as --leave-space asks",
                scene.other.url
            ),
        );
        assert_eq!(said.matches(&format!("{space} is left at")).count(), 1);
    }
    // Without the flags the question is still there.
    scene
        .finish()
        .stopped(&["Run move-in again without --token"]);
    let again = [&flags[..], &TOKEN].concat();
    scene.run(scene.in_args(), &again).done();
    assert_eq!(is_here(&scene), before);
    assert_eq!(notes(&scene.here(), &scene.did, &third), ["talk"]);
    assert_eq!(
        members(&scene.here(), &third),
        Some(vec![scene.stays.clone()])
    );
    is_home(&scene);
}

#[test]
fn a_space_that_is_left_is_not_asked_for() {
    // One whose repo cannot be had there does not keep the others out.
    let scene = Scene::coming("left-ill");
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[], false);
    write(&there, &scene.did, &own, "one", "hello", &[]);
    write(&there, &scene.did, &far, "two", "from afar", &[]);
    drop(there);
    let ailing = far.clone();
    scene.other.twist(move |req| {
        let methods = ["getLatestCommit", "getRepo", "getBlob"];
        let of_it = methods.iter().any(|name| {
            req.nsid == format!("com.atproto.space.{name}") && req.asked("space") == ailing
        });
        of_it.then(ill)
    });
    scene
        .copy()
        .stopped(&["could not be copied", &far, "--leave-space"]);
    let flags = ["--leave-space", &far];
    scene.run(scene.in_args(), &flags).done();
    let finish = [&flags[..], &TOKEN].concat();
    scene.run(scene.in_args(), &finish).done();
    is_home(&scene);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
    assert_eq!(notes(&scene.here(), &scene.did, &far), [""; 0]);
}

/// Who is let in there now would else read what is here, should it be left as it is
/// after all.
#[test]
fn a_copy_whose_repo_cannot_be_had_leaves_the_members_here_as_they_are() {
    let scene = begun_anew("stopped");
    let own = scene.own();
    let before = is_here(&scene);
    let flags = ["--replace-space", &own, "--leave-space", &scene.far()];
    let of = own.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.space.getRepo" && req.asked("space") == of).then(ill)
    });
    scene
        .run(scene.in_args(), &flags)
        .stopped(&["could not be copied", &own]);
    assert_eq!(is_here(&scene), before);
    scene.other.straight();
    // Nothing of it was replaced, so whether it may be is asked again.
    let rest = ["--leave-space", &scene.far()];
    scene
        .run(scene.in_args(), &rest)
        .stopped(&["could not be copied", &format!("--replace-space {own}")]);
    assert_eq!(is_here(&scene), before);
    scene.run(scene.in_args(), &flags).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["new"]);
    assert_eq!(members(&scene.here(), &own), Some(vec![]));
}

#[test]
fn a_space_that_is_named_wrongly_is_refused_before_anything_is_done() {
    let scene = begun_anew("wrong");
    let own = scene.own();
    let wrong = [
        (
            vec!["--leave-space", "own"],
            "which is not the name of a space",
        ),
        (
            vec!["--replace-space", "own"],
            "which is not the name of a space",
        ),
        (
            vec!["--leave-space", &own, "--replace-space", &own],
            "is given to both",
        ),
        (
            vec!["--without-spaces", "--replace-space", &own],
            "give one of them",
        ),
        (vec!["--leave-space"], "--leave-space needs a value"),
    ];
    scene.other.asked("com.atproto.server.createSession");
    for (flags, why) in wrong {
        scene.run(scene.in_args(), &flags).stopped(&[why]);
    }
    assert_eq!(scene.other.asked("com.atproto.server.createSession"), 0);
    // One that is a space, and nobody's here or there.
    let before = is_here(&scene);
    let typo = room(&scene.did, "onw");
    let (own, far) = (scene.own(), scene.far());
    let flags = [
        "--leave-space",
        &own,
        "--leave-space",
        &far,
        "--leave-space",
        &typo,
    ];
    scene.run(scene.in_args(), &flags).stopped(&[
        "nothing is known of",
        &typo,
        "No code has been asked for",
    ]);
    assert_eq!(scene.other.asked(CODE), 0);
    assert_eq!(is_here(&scene), before);
}

/// Has the second run stop once the directory has taken the operation, without
/// having heard that it did.
fn made_and_not_known(scene: &Scene) {
    let (taken, did) = (scene.directory.clone(), scene.did.clone());
    let moves = scene.directory.log(&scene.did).len();
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            taken.take(&did, solarpds_drisl::from_json(&req.body).unwrap());
        }
        (taken.log(&did).len() > moves).then(ill)
    });
    assert!(!scene.finish().ok);
    scene.directory.straight();
}

#[test]
fn what_stayed_here_is_not_replaced_once_the_move_is_made() {
    // The directory took the operation and did not say so. Meanwhile an app
    // makes the one space it knows at the old server.
    let scene = Scene::going("made");
    let own = scene.own();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR, &scene.stays], false);
    write(&here, &scene.did, &own, "letters", "years of them", &[]);
    drop(here);
    scene.leave(&["--without-spaces"]).done();
    let before = is_here(&scene);
    scene.copy().done();
    made_and_not_known(&scene);
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[], false);
    write(&there, &scene.did, &own, "new", "one line", &[]);
    drop(there);
    let said = scene.finish().done();
    says(&said, "already: finishing the move");
    says(&said, &format!("{own} was not copied"));
    assert_eq!(is_here(&scene), before);
    is_home(&scene);
}

/// Who is in a space is brought by the run that finishes the move, also where the
/// account has written nothing. What is written here is not deleted by it any more,
/// and who has been let in there since that was deleted is not let in to it.
#[test]
fn a_space_in_which_nothing_is_written_yet_comes_once_the_move_is_made() {
    let scene = Scene::coming("made-empty");
    let (own, fresh) = (scene.own(), room(&scene.did, "fresh"));
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[], false);
    write(&there, &scene.did, &own, "letters", "years of them", &[]);
    scene.copy().done();
    made_and_not_known(&scene);
    found(&there, &scene.did, &fresh, &[FAR], false);
    enrol(&there, &own, &[FAR]);
    wipe(&there, &scene.did, &own);
    let said = scene.finish().done();
    says(&said, "already: finishing the move");
    let let_in = Some(vec![FAR.to_owned()]);
    assert_eq!(members(&scene.here(), &fresh), let_in, "{said}");
    assert_eq!(members(&scene.here(), &own), Some(vec![]), "{said}");
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["letters"]);
    let of = &scene.other.url;
    let stays = format!("{of} has nothing of {}'s in {own} any more", scene.did);
    says(&said, &stays);
    says(&said, &format!("those at {of} have been changed since"));
    says(&said, "look with an app at who is in the space");
    is_home(&scene);
}

// ── What went along, and is gone where it went ──

/// Someone who left with a space of their own and a repo in another, and comes
/// home.
fn went_along(name: &str) -> Scene {
    let scene = Scene::going(name);
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    write(&here, &scene.did, &own, "letters", "years of them", &[]);
    write(&here, &scene.did, &far, "letters", "years of them", &[]);
    drop(here);
    scene.leave(&[]).done();
    scene
}

#[test]
fn what_is_gone_where_it_went_goes_here_and_is_said_once() {
    let scene = went_along("gone");
    no_repos_there(&scene);
    // A space of its own that is there with no repo in it may be from a copy that the server
    // was put back to, so that is asked about. In somebody else's nothing tells of that.
    let own = scene.own();
    let said = scene
        .copy()
        .stopped(&["has it with nothing of", "--replace-space", &own]);
    let gone = format!(
        "{}: {} has nothing of {}'s in it any more, and what was here of it from before is \
         deleted here too",
        scene.far(),
        scene.other.url,
        scene.did
    );
    says(&said, &gone);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["letters"]);
    scene
        .run(scene.in_args(), &["--replace-space", &own])
        .done();
    let empty = (vec![], vec![], Some(vec![FAR.to_owned()]));
    assert_eq!(is_here(&scene), empty);
    let said = scene.copy().done();
    assert!(!said.contains("any more"), "{said}");
    scene.finish().done();
    assert_eq!(is_here(&scene), empty);
    is_home(&scene);
}

#[test]
fn a_list_that_leaves_a_space_out_deletes_nothing_here() {
    let scene = went_along("left-out");
    let far = scene.far();
    let before = is_here(&scene).1;
    let own = scene.own();
    scene.other.twist(move |req| {
        (req.nsid == LIST).then(|| Reply::json(&json!({"spaces": [{"space": own}]})))
    });
    scene
        .copy()
        .stopped(&["could not be copied", &far, "leaves it out of its list"]);
    assert_eq!(is_here(&scene).1, before);
    assert_eq!(scene.other.asked(CODE), 0);
    // Nor does one that will not say.
    let own = scene.own();
    scene.other.twist(move |req| match req.nsid.as_str() {
        LIST => Some(Reply::json(&json!({"spaces": [{"space": own}]}))),
        "com.atproto.space.getLatestCommit" => Some(ill()),
        _ => None,
    });
    scene.copy().stopped(&["could not be copied", &far]);
    assert_eq!(is_here(&scene).1, before);
    scene.other.straight();
    scene.copy().done();
    scene.finish().done();
    assert_eq!(is_here(&scene).1, before);
}

#[test]
fn what_is_deleted_there_between_the_two_runs_is_noticed() {
    let scene = went_along("in-between");
    let before = is_here(&scene);
    scene.copy().done();
    no_repos_there(&scene);
    let own = scene.own();
    let again = "Run move-in again without --token";
    scene
        .finish()
        .stopped(&["has it with nothing of", &own, again]);
    assert_eq!(scene.other.asked(SIGN), 0, "something was signed");
    assert_eq!(is_here(&scene).1, before.1);
    // In somebody else's space it is not asked, but it is not done before it is said.
    let kept = [&["--leave-space", own.as_str()][..], &TOKEN].concat();
    scene.run(scene.in_args(), &kept).stopped(&[
        "any more",
        "run move-in again without --token to delete it here too",
    ]);
    assert_eq!(scene.other.asked(SIGN), 0, "something was signed");
    assert_eq!(is_here(&scene).1, before.1);
    let chosen = ["--replace-space", own.as_str()];
    scene.run(scene.in_args(), &chosen).done();
    scene.finish().done();
    assert_eq!(is_here(&scene), (vec![], vec![], Some(vec![FAR.into()])));
    is_home(&scene);
}

#[test]
fn what_never_went_along_is_not_deleted_for_being_nowhere_else() {
    let scene = Scene::going("stayed");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "letters", "of years", &[]);
    scene.leave(&["--without-spaces"]).done();
    scene.copy().done();
    scene.finish().done();
    assert_eq!(notes(&scene.here(), &scene.did, &far), ["letters"]);
    is_home(&scene);
}

#[test]
fn whoever_comes_home_without_their_spaces_is_told_what_is_here_of_them() {
    let scene = went_along("without");
    let (own, far) = (scene.own(), scene.far());
    let before = is_here(&scene).1;
    no_repos_there(&scene);
    let words = [
        own,
        far,
        format!("is as it was when {} left", scene.did),
        format!("deleted at {} since is not known here", scene.other.url),
    ];
    let flags = ["--without-spaces"];
    let copied = scene.run(scene.in_args(), &flags).done();
    let finished = scene
        .run(scene.in_args(), &[&flags[..], &TOKEN].concat())
        .done();
    for said in [copied, finished] {
        for words in &words {
            says(&said, words);
        }
    }
    assert_eq!(is_here(&scene).1, before);
    is_home(&scene);
}

// ── A space that somebody who lives here keeps ──

/// The space of the one who stays here, with both people in it and what they
/// wrote there themselves.
fn neighbours(here: &Store, stays: &str, did: &str) -> String {
    let theirs = room(stays, "theirs");
    found(here, stays, &theirs, &[did], false);
    write(here, stays, &theirs, "letters", "years of them", &[]);
    theirs
}

/// It is as whoever keeps it left it.
fn is_theirs(scene: &Scene, theirs: &str) {
    let here = scene.here();
    assert_eq!(members(&here, theirs), Some(vec![scene.did.clone()]));
    assert_eq!(notes(&here, &scene.stays, theirs), ["letters"]);
}

#[test]
fn whoever_wrote_in_a_space_that_is_kept_here_can_come_here() {
    let scene = Scene::coming("neighbours");
    let theirs = neighbours(&scene.here(), &scene.stays, &scene.did);
    write(
        &scene.other.store(),
        &scene.did,
        &theirs,
        "one",
        "mine",
        &[],
    );
    scene.copy().done();
    assert_eq!(notes(&scene.here(), &scene.did, &theirs), ["one"]);
    is_theirs(&scene, &theirs);
    // What they write in between is brought along, as from any other space.
    write(
        &scene.other.store(),
        &scene.did,
        &theirs,
        "two",
        "mine",
        &[],
    );
    scene
        .finish()
        .stopped(&[&format!("has been written to in {theirs}")]);
    scene.copy().done();
    scene.finish().done();
    assert_eq!(notes(&scene.here(), &scene.did, &theirs), ["one", "two"]);
    is_theirs(&scene, &theirs);
    is_home(&scene);
}

#[test]
fn what_somebody_here_keeps_is_not_deleted_for_who_comes_home() {
    // Whoever stays has come here by a move too, and their space with them.
    for (name, moved_in) in [("kept", false), ("kept-moved", true)] {
        let scene = Scene::going(name);
        let here = scene.here();
        let theirs = neighbours(&here, &scene.stays, &scene.did);
        if moved_in {
            let who = here.account(&scene.stays).unwrap().unwrap();
            let hosted = here.hosted_space(space(&theirs)).unwrap().unwrap();
            let mut archive = Vec::new();
            here.space_meta_export(&hosted, &mut archive).unwrap();
            here.deactivate(&scene.stays, now()).unwrap();
            here.space_meta_import(&who, space(&theirs), &mut &archive[..], now())
                .unwrap();
            here.activate(&scene.stays, now()).unwrap();
        }
        write(&here, &scene.did, &theirs, "mine", "a line", &[]);
        drop(here);
        scene.leave(&[]).done();
        no_repos_there(&scene);
        // Nor if the space is named to the command.
        for flags in [
            &[][..],
            &["--replace-space", &theirs],
            &["--leave-space", &theirs],
        ] {
            scene.run(scene.in_args(), flags).done();
            is_theirs(&scene, &theirs);
            assert!(notes(&scene.here(), &scene.did, &theirs).is_empty());
        }
        scene.finish().done();
        is_theirs(&scene, &theirs);
        is_home(&scene);
    }
}

/// Of a space of the same name, with the same people in it and nothing written,
/// only who has written since is taken. That is not that the account's own letters
/// have been there, and gone.
#[test]
fn a_space_that_was_made_alike_there_does_not_empty_what_is_here() {
    let scene = Scene::going("alike");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(
        &scene.here(),
        &scene.did,
        &own,
        "letters",
        "years of them",
        &[],
    );
    scene.leave(&["--without-spaces"]).done();
    found(&scene.other.store(), &scene.did, &own, &[FAR], false);
    for run in 0..3 {
        let said = if run < 2 {
            scene.copy()
        } else {
            scene.finish()
        };
        let said = said.done();
        let here = scene.here();
        assert_eq!(
            notes(&here, &scene.did, &own),
            ["letters"],
            "run {run}: {said}"
        );
        assert_eq!(members(&here, &own), Some(vec![FAR.to_owned()]));
    }
    is_home(&scene);
}

/// Once the directory names this server the old one does not say any more what the
/// account has: nothing is deleted here for it, and nothing is left unsaid. What it
/// leaves out of its list, and has, is asked for by name.
#[test]
fn what_the_old_server_has_no_more_once_the_move_is_made_is_named() {
    let scene = Scene::coming("made-gone");
    let (own, far, late) = (scene.own(), scene.far(), room(FAR, "late"));
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    for uri in [&own, &far, &late] {
        write(&there, &scene.did, uri, "letters", "years of them", &[]);
    }
    scene.copy().done();
    made_and_not_known(&scene);
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
    wipe(&there, &scene.did, &far);
    write(&there, &scene.did, &late, "new", "one line", &[]);
    let (pds, left_out, none) = (scene.other.clone(), late.clone(), far.clone());
    scene.other.twist(move |req| {
        // It keeps no repo that has nothing in it.
        if req.nsid.ends_with(".getLatestCommit") && req.asked("space") == none {
            return Some(Reply::error(400, "RepoNotFound", "Could not find repo"));
        }
        (req.nsid == LIST).then(|| {
            let mut page: serde_json::Value =
                serde_json::from_slice(&pds.answer(req).body).unwrap();
            let all = page["spaces"].as_array_mut().unwrap();
            all.retain(|one| one["space"] != left_out.as_str() && one["space"] != none.as_str());
            Reply::json(&page)
        })
    });
    let said = scene.finish().done();
    for uri in [&own, &far] {
        let gone = format!("has nothing of {}'s in {uri} any more", scene.did);
        says(&said, &gone);
        assert_eq!(notes(&scene.here(), &scene.did, uri), ["letters"]);
    }
    says(&said, "delete it here with an app if it is to go");
    assert_eq!(notes(&scene.here(), &scene.did, &late), ["letters", "new"]);
    is_home(&scene);
}
