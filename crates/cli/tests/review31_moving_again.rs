//! `move-out` run again: to finish as it says, some time later, and a second
//! time while the first is still at it.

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
use review31_moving::{Scene, owed_elsewhere};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// What a server says that is ill.
fn ill() -> Reply {
    Reply::error(500, "InternalServerError", "Internal Server Error")
}

/// Leaves, and is cut short when all that is left is to let go of the spaces
/// here: the new server does not say which it has.
fn leaves_all_but_letting_go(scene: &Scene) {
    let gone = Arc::new(AtomicBool::new(false));
    scene.other.twist(move |req| {
        if req.nsid == "com.atproto.server.activateAccount" {
            gone.store(true, Ordering::SeqCst);
        }
        (req.nsid == "com.atproto.space.listSpaces" && gone.load(Ordering::SeqCst)).then(ill)
    });
    scene.leave(&[]).stopped(&[
        "has moved, but its spaces have not been let go of here",
        "run this same command again to finish the move",
    ]);
    scene.other.straight();
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
}

#[test]
fn a_space_made_again_where_it_went_is_not_deleted_by_finishing_the_move() {
    let scene = Scene::going("again-there");
    let own = scene.own();
    let here = scene.here();
    // It was deleted here once, and nobody has thought of it since.
    found(&here, &scene.did, &own, &[FAR], false);
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    found(&here, &scene.did, &room(&scene.did, "other"), &[], false);
    drop(here);
    leaves_all_but_letting_go(&scene);

    // The account is active where it went. An app makes its one space there.
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "new", "the only copy", &[]);
    drop(there);
    let asked = "com.atproto.space.deleteSpace";
    scene.other.asked(asked);
    let said = scene.leave(&[]).done();
    assert_eq!(
        notes(&scene.other.store(), &scene.did, &own),
        ["new"],
        "what was made since is deleted at the new server; the program said:\n{said}"
    );
    assert_eq!(scene.other.asked(asked), 0);
    says(&said, &format!("{own} was deleted here, and"));
    says(&said, "delete it there with an app");
}

#[test]
fn a_space_deleted_where_it_went_does_not_hold_the_others_here() {
    let scene = Scene::going("deleted-there");
    let (one, two) = (room(&scene.did, "one"), room(&scene.did, "two"));
    let here = scene.here();
    found(&here, &scene.did, &one, &[], false);
    found(&here, &scene.did, &two, &[&scene.stays], false);
    drop(here);
    leaves_all_but_letting_go(&scene);
    let there = scene.other.store();
    let hosted = there.hosted_space(space(&one)).unwrap().unwrap();
    there.space_delete(&hosted, now()).unwrap();
    drop(there);
    let ran = scene.leave(&[]);
    write(&scene.here(), &scene.stays, &two, "hello", "hello?", &[]);
    assert!(
        owed_elsewhere(&scene.here()).contains(&(scene.stays.clone(), two)),
        "what others here write in the other space never leaves this server, and to finish the \
         move is no way out:\n{}",
        ran.said
    );
    // The one it does not have is still here, and named, with what to do.
    ran.stopped(&[
        "does not have",
        &one,
        "have not been let go of here",
        "with `--let-go <space>`",
    ]);
    assert_eq!(members(&scene.here(), &one), Some(vec![]));
    scene.leave(&["--let-go", &one]).done();
    assert_eq!(members(&scene.here(), &one), None);
    // And when the account comes home it has not come back.
    scene.copy().done();
    scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(members(&scene.here(), &one), None);
}

/// Stops a program that was started here, as Ctrl-Z does, or has it go on.
fn signal(child: &Child, what: &str) {
    let sent = Command::new("kill")
        .args([what, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
}

#[test]
fn a_run_that_was_overtaken_does_not_make_the_account_active_here() {
    let scene = Scene::going("twice");
    found(&scene.here(), &scene.did, &scene.own(), &[FAR], false);
    // As the directory does: what does not come after the last is refused.
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        (req.method == "POST" && directory.log(&did).len() > 1)
            .then(|| Reply::error(400, "InvalidRequest", "Operations not correctly ordered"))
    });
    // The first run is held up while it sends the repo.
    let reached = Arc::new(AtomicBool::new(false));
    let (flag, first) = (reached.clone(), AtomicBool::new(true));
    scene.other.twist(move |req| {
        if req.nsid == "com.atproto.repo.importRepo" && first.swap(false, Ordering::SeqCst) {
            flag.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(300));
        }
        None
    });
    let slow = solarpds(&scene.dir, &scene.out_args())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    while !reached.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    signal(&slow, "-STOP");
    // Whoever started it starts another, which goes through.
    let quick = scene.leave(&[]);
    let there = active(&scene.other.store(), &scene.did);
    let here = active(&scene.here(), &scene.did);
    signal(&slow, "-CONT");
    let slow = Ran::of(&slow.wait_with_output().unwrap());
    says(&quick.done(), "it is active there and deactivated here");
    assert_eq!((here, there), (Some(false), Some(true)));
    assert_eq!(scene.directory.log(&scene.did).len(), 2);
    assert_eq!(
        active(&scene.here(), &scene.did),
        Some(false),
        "it is active at both now; the first run said:\n{}",
        slow.said
    );
}
