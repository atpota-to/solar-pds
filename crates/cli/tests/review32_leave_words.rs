//! What a move says of the account when it stops, held against what is so.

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
use review32_leave::*;

fn ill() -> Reply {
    Reply::error(500, "InternalServerError", "Internal Server Error")
}

/// Somebody who is on their way out and whose run was killed at one request:
/// deactivated here, and not active anywhere yet.
fn killed_at(name: &str, how: How) -> Scene {
    let scene = Scene::going(name);
    furnish(&scene, &scene.here());
    let killed = Meddler::with_first("POST directory", how);
    meddled(&scene, &scene.out_args(), &killed, &|| ());
    let so = whereabouts(&scene);
    assert!(!so.here && !so.there, "{} {so:?}", killed.name());
    scene
}

/// The document says that a run says so of an account that was deactivated
/// before it, however it ends.
#[test]
fn an_account_left_deactivated_is_said_to_be_so_when_the_directory_is_down() {
    let scene = killed_at("words-down", How::KillBefore);
    scene.directory.twist(|_| Some(ill()));
    let ran = scene.leave(&[]);
    assert!(!ran.ok);
    assert!(
        ran.said.contains("is inactive here until"),
        "it takes no writes here and is not active there, and all that is said is:\n{}",
        ran.said
    );
}

#[test]
fn an_account_that_is_active_nowhere_is_said_to_be_so_when_the_new_server_is_ill() {
    let scene = killed_at("words-ill", How::KillAfter);
    assert!(whereabouts(&scene).named_there);
    scene.other.twist(|_| Some(ill()));
    let ran = scene.leave(&[]);
    assert!(!ran.ok);
    assert!(
        ran.said.contains("may not be active at the one it went to"),
        "the directory names the new server, it is active at neither, and all that is said \
         is:\n{}",
        ran.said
    );
}

#[test]
fn a_space_that_is_left_at_the_old_server_is_not_said_to_be_here() {
    let scene = Scene::coming("words-left");
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "one", "in my own", &[]);
    write(&there, &scene.did, &far, "one", "in another's", &[]);
    let mut args = scene.in_args();
    args.extend(["--leave-space", &own, "--leave-space", &far]);
    let said = Ran::of(&solarpds(&scene.dir, &args).output().unwrap()).done();
    let here = [&own, &far].map(|uri| records(&scene.here(), &scene.did, uri));
    assert_eq!(here, [None, None]);
    assert!(
        !said.contains("2 of them are here"),
        "neither of the two is here:\n{said}"
    );
}

#[test]
fn an_account_that_may_be_active_there_is_not_said_not_to_be() {
    let scene = Scene::going("words-late");
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.server.activateAccount").then(|| {
            other.answer(req);
            Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
        })
    });
    let ran = scene.leave(&[]);
    assert!(!ran.ok && whereabouts(&scene).there);
    assert!(
        !ran.said.contains("where it is not active yet"),
        "it is active there, and what is said is:\n{}",
        ran.said
    );
}

/// A space of which the new server has something older is let go of by its name.
/// What was written last is then in this store alone, and stays when the account
/// comes home.
#[test]
fn what_is_let_go_of_by_name_and_is_nowhere_else_is_said_to_be_so() {
    let scene = Scene::going("words-let-go");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "one", "at both", &[]);
    // It has left, and is active at the new server, which this one does not know. While the
    // operation is on its way the store takes no write at all.
    let activate = "com.atproto.server.activateAccount";
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == activate).then(|| {
            other.answer(req);
            ill()
        })
    });
    assert!(!scene.leave(&[]).ok);
    straight(&scene);
    while_active(&scene.here(), &scene.did, || {
        write(&scene.here(), &scene.did, &own, "two", "only here", &[]);
    });
    let before = scene.leave(&[]);
    assert!(!before.ok, "{}", before.said);
    says(&before.said, "is not let go of here");
    let said = scene.leave(&["--let-go", &own]).done();
    assert_eq!(notes(&scene.other.store(), &scene.did, &own), ["one"]);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one", "two"]);
    scene.copy().done();
    let home = notes(&scene.here(), &scene.did, &own);
    assert!(
        said.contains("nowhere else"),
        "one of the two notes is in this store alone, and after coming home {home:?} are here. \
         What was said of it is:\n{said}"
    );
}

/// `wake` holds the clock against what was written in spaces too, and says so.
#[test]
fn a_space_that_is_ahead_of_the_clock_is_named_by_wake() {
    let scene = Scene::going("words-wake");
    let ahead = now() + 3_600_000_000;
    let store = scene.here();
    let who = store.account(&scene.did).unwrap().unwrap();
    let record = note("from later", &[]);
    let put = solarpds_store::space::SpaceWrite::Put {
        path: solarpds_syntax::RepoPath::new("com.example.note/one").unwrap(),
        record: &record,
    };
    let far = scene.far();
    store
        .space_write(&who, space(&far), &[put], ahead)
        .unwrap()
        .unwrap();
    drop(store);
    let run = |line: &str| pasted(&scene.dir, line);
    run("solarpds wind-down here.db").done();
    let ran = run("solarpds wake here.db");
    assert!(!ran.ok && ran.said.contains("a space's"), "{}", ran.said);
    run("solarpds wake here.db --trust-clock").done();
}
