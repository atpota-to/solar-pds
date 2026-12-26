//! Moves that stop, and that nothing that is said gets any further.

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
use solarpds_store::Store;
use solarpds_testkit::run;
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// A session at another server ends: at the reference two hours after it was
/// begun. Pictures in the public repo are asked after, and each run sends those
/// that are missing; those in spaces are all sent again.
#[test]
fn pictures_that_take_longer_than_a_session_lasts_all_get_there_in_the_end() {
    let scene = Scene::going("long");
    let own = scene.own();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    for n in 0..10u8 {
        write(
            &here,
            &scene.did,
            &own,
            &format!("n{n}"),
            "a picture",
            &[&[n; 100]],
        );
    }
    drop(here);
    // Four go in before a session is over.
    let mut left = 0;
    scene.other.twist(move |req| {
        match req.nsid.as_str() {
            "com.atproto.server.createSession" | "com.atproto.server.createAccount" => left = 4,
            "com.atproto.repo.uploadBlob" if left == 0 => {
                return Some(Reply::error(400, "ExpiredToken", "Token has expired"));
            }
            "com.atproto.repo.uploadBlob" => left -= 1,
            _ => {}
        }
        None
    });
    let mut said = Vec::new();
    let mut sent = Vec::new();
    for _ in 0..6 {
        let ran = scene.leave(&[]);
        sent.push(scene.other.asked("com.atproto.repo.uploadBlob"));
        if ran.ok {
            return;
        }
        said.push(ran.said);
    }
    panic!(
        "ten pictures were sent {sent:?} at a time in six runs, and the account has not moved. \
         The last run said:\n{}",
        said.last().unwrap()
    );
}

/// The commands that the runs before it have printed, in the order they were.
#[test]
fn an_account_that_is_active_here_as_was_offered_can_still_be_moved() {
    let scene = Scene::going("offered");
    furnish(&scene, &scene.here());
    // The directory takes the operation, and shows it only later.
    stale(&scene);
    assert!(!scene.leave(&[]).ok);
    let second = scene.leave(&[]);
    assert!(!second.ok && whereabouts(&scene).named_there);
    says(&second.said, "to stay");
    pasted(&scene.dir, &printed(&second.said, "solarpds activate")).done();
    straight(&scene);
    let so = whereabouts(&scene);
    let ran = scene.leave(&[]);
    assert!(
        ran.ok || ran.said.contains("solarpds deactivate"),
        "after that it is {so:?}, and moving it once more says only:\n{}",
        ran.said
    );
}

/// The same with a directory that was slow to take it.
#[test]
fn an_account_that_was_moved_after_all_can_be_put_right() {
    let scene = Scene::going("after-all");
    furnish(&scene, &scene.here());
    let (directory, late) = (
        scene.directory.clone(),
        std::sync::Arc::new(Mutex::new(None)),
    );
    let kept = late.clone();
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            *kept.lock().unwrap() = Some(req.body.clone());
            return Some(Reply::error(504, "UpstreamTimeout", "Gateway Timeout"));
        }
        Some(directory_does(&directory, req))
    });
    let first = scene.leave(&[]);
    // It names this server when it is looked at, so the account is made active,
    // as is said for that case; and then it takes the operation.
    assert!(!first.ok && !whereabouts(&scene).named_there);
    let activate = format!("solarpds activate here.db {}", scene.did);
    says(&first.said, &activate);
    let plc = format!(" --plc {}", scene.directory.url);
    pasted(&scene.dir, &(activate + &plc)).done();
    let op = late.lock().unwrap().take().unwrap();
    scene
        .directory
        .take(&scene.did, solarpds_drisl::from_json(&op).unwrap());
    straight(&scene);
    let ran = scene.leave(&[]);
    assert!(
        ran.ok || ran.said.contains("solarpds deactivate"),
        "it is {:?}, and running the same command again says only:\n{}",
        whereabouts(&scene),
        ran.said
    );
}

/// The directory has taken the operation of a move in, and then the server that
/// the account leaves is gone, as may be why it is left.
#[test]
fn a_move_in_is_finished_when_the_old_server_is_gone_by_then() {
    let scene = Scene::coming("gone");
    let uris = furnish(&scene, &scene.other.store());
    straight(&scene);
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(match directory.log(&did).len() {
            1 => reply,
            _ => Reply::error(504, "UpstreamTimeout", "Gateway Timeout"),
        })
    });
    let first = scene.finish();
    says(&first.said, "that finishes the move");
    straight(&scene);
    assert!(!first.ok && !whereabouts(&scene).named_there);
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad Gateway")));
    // By the name it says which DID to give.
    let again = scene.finish_by_did();
    let activate = pasted(
        &scene.dir,
        &format!(
            "solarpds activate here.db {} --plc {}",
            scene.did, scene.directory.url
        ),
    );
    assert!(
        whereabouts(&scene).here || again.said.contains("solarpds identity"),
        "the directory names this server, where the account is with {} spaces, and it is not \
         active here. The same command again says:\n{}and `solarpds activate`:\n{}",
        had(&scene.here(), &scene.did, &uris).len(),
        again.said,
        activate.said
    );
}

/// The steps of docs/power.md, "after a copy is put back", with an account that
/// has moved away since the copy was made.
#[test]
fn an_account_that_moved_away_since_is_not_active_here_after_a_copy_is_put_back() {
    let scene = Scene::going("copy");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(
        &scene.here(),
        &scene.did,
        &own,
        "one",
        "before",
        &[b"a picture"],
    );
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp -r here.db here.db.blobs copy/");
    run("solarpds wake here.db");
    scene.leave(&[]).done();
    assert_eq!(members(&scene.here(), &own), None);
    run("rm -rf here.db here.db-* here.db.blobs && cp -r copy/. .");
    let mut said = String::new();
    for step in [
        "solarpds wake here.db",
        "solarpds spaces check here.db",
        "solarpds spaces renew here.db --trust-clock",
        "solarpds spaces list here.db",
    ] {
        said.push_str(&run(step));
    }
    // Whoever stays writes in the space as before, and is told that it is here.
    write(&scene.here(), &scene.stays, &own, "guest", "to nobody", &[]);
    let owed = review31_moving::owed_elsewhere(&scene.here());
    let so = whereabouts(&scene);
    let ran = scene.leave(&[]);
    // What nothing says to do: and since all of it has been renewed by then, it
    // is later here than where the account lives.
    run(&format!("solarpds deactivate here.db {}", scene.did));
    let after = scene.leave(&[]);
    assert!(
        !(so.here && so.there) || said.contains("moved"),
        "it is active at both after all the steps, what a neighbour writes in its space is owed \
         to {owed:?}, and nothing has said so. `move-out` says:\n{}\nand once it is \
         deactivated:\n{}",
        ran.said,
        after.said
    );
}

/// Two runs at once, of which the first fails when the second has sent all:
/// it makes the account active here again, as if there were no other.
#[test]
fn what_is_written_here_between_two_runs_does_not_stay_behind_without_a_word() {
    let scene = Scene::going("between");
    std::fs::write(
        scene.dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"a","createdAt":"2026-12-01T01:00:00.000Z"}"#,
    )
    .unwrap();
    write(
        &scene.here(),
        &scene.did,
        &scene.far(),
        "one",
        "before",
        &[],
    );
    let meddler = Meddler::new(7, How::OvertakenIll);
    let second = Mutex::new(None);
    meddled(&scene, &scene.out_args(), &meddler, &|| {
        let child = solarpds(&scene.dir, &scene.out_args())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let first = meddler.pid.load(Ordering::SeqCst);
        let (dir, did) = (scene.dir.0.clone(), scene.did.clone());
        let write = format!("write here.db {did} create app.bsky.feed.post post.json");
        // The last that is asked of the new server before the directory is told: what
        // it has of the space it was sent. It is asked before, too, what it has.
        let mut sent = false;
        scene.other.twist(move |req| {
            sent |= req.nsid == "com.atproto.space.importRepo";
            if sent && req.nsid == "com.atproto.space.getLatestCommit" {
                signal(first, "-CONT");
                let here = Store::open_existing(&dir.join("here.db")).unwrap();
                while active(&here, &did) != Some(true) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let ran = run::command(env!("CARGO_BIN_EXE_solarpds"))
                    .args(write.split(' '))
                    .current_dir(&dir)
                    .status();
                assert!(ran.unwrap().success());
            }
            None
        });
        let ran = child.wait_with_output().unwrap();
        *second.lock().unwrap() = Some(Ran::of(&ran));
    });
    assert_eq!(meddler.name(), "repo.importRepo");
    let second = second.into_inner().unwrap().unwrap();
    let at = |store: Store| store.account(&scene.did).unwrap().unwrap().rev;
    let (here, there) = (at(scene.here()), at(scene.other.store()));
    assert!(
        !second.ok || here <= there,
        "the repo is at {here} here and at {there} there: the post in between is nowhere but \
         here, where nobody is served it. The run that went through said:\n{}",
        second.said
    );
}
