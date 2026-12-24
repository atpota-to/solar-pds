//! Moves that something comes in the way of, and the way on from there: a session
//! that ends, a server or a directory that is ill, an account that is active in
//! two places or in none, and what is printed for each of them, run as it stands.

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

const SESSION: &str = "com.atproto.server.createSession";

/// Has every session at the other server end after four of the requests with this
/// name.
fn short_sessions(scene: &Scene, nsid: &'static str, over: fn() -> Reply) {
    let mut left = 0;
    scene.other.twist(move |req| {
        match req.nsid.as_str() {
            SESSION | "com.atproto.server.createAccount" => left = 4,
            name if name == nsid && left == 0 => return Some(over()),
            name if name == nsid => left -= 1,
            _ => {}
        }
        None
    });
}

/// Ten pictures in a space of the account's own.
fn pictures(scene: &Scene, store: &solarpds_store::Store) {
    let own = scene.own();
    found(store, &scene.did, &own, &[FAR], false);
    for n in 0..10u8 {
        let key = format!("n{n}");
        write(store, &scene.did, &own, &key, "a picture", &[&[n; 100]]);
    }
}

fn expired() -> Reply {
    Reply::error(400, "ExpiredToken", "Token has expired")
}

fn refused() -> Reply {
    Reply::error(401, "InvalidToken", "Token could not be verified")
}

#[test]
fn a_session_that_ends_on_the_way_is_begun_again() {
    let scene = Scene::going("session-out");
    pictures(&scene, &scene.here());
    short_sessions(&scene, "com.atproto.repo.uploadBlob", expired);
    let said = scene.leave(&[]).done();
    says(&said, "with 10 blobs");
    // It was made there, and is signed in to for the first time after four, and once
    // more after eight.
    assert_eq!(scene.other.asked("com.atproto.server.createAccount"), 1);
    assert_eq!(scene.other.asked("com.atproto.repo.uploadBlob"), 12);
    assert!(!said.contains("the-password"));

    let scene = Scene::coming("session-in");
    pictures(&scene, &scene.other.store());
    short_sessions(&scene, "com.atproto.space.getBlob", refused);
    let said = scene.copy().done();
    says(
        &said,
        "10 blobs copied this time, 0 the records in them refer to not here",
    );
    scene.finish().done();
}

/// No run goes on asking for one session after the other.
#[test]
fn a_server_that_takes_no_session_is_asked_for_one_once_more() {
    for over in [expired, refused] {
        let scene = Scene::going("no-session");
        let did = scene.did.clone();
        scene.other.twist(move |req| (req.who == did).then(over));
        let said = scene.leave(&[]).stopped(&["Token"]);
        // The first is asked for before the account is made there.
        assert_eq!(scene.other.asked(SESSION), 2, "{said}");
        assert!(whereabouts(&scene).here);
    }
}

/// A first run left the account deactivated here, and the next does not get as far
/// as to say what is to become of it.
#[test]
fn whoever_was_left_deactivated_is_told_so_by_whatever_stops_the_next_run() {
    let scene = Scene::going("left-so");
    let killed = Meddler::new(6, How::KillAfter);
    meddled(&scene, &scene.out_args(), &killed, &|| ());
    assert!(!whereabouts(&scene).here && !whereabouts(&scene).named_there);
    let so = format!("{} is deactivated here, from before this run", scene.did);
    let activate = format!("solarpds activate here.db {}", scene.did);

    // The server is on its way to sleep.
    pasted(&scene.dir, "solarpds wind-down here.db").done();
    let said = scene
        .leave(&[])
        .stopped(&["writes are closed", &so, &activate]);
    assert_eq!(said.matches("deactivated here").count(), 1, "{said}");
    pasted(&scene.dir, "solarpds wake here.db").done();
    // The directory is ill.
    let ill = || Reply::error(500, "InternalServerError", "Internal Server Error");
    scene.directory.twist(move |_| Some(ill()));
    scene.leave(&[]).stopped(&[&so, &activate]);
    straight(&scene);
    // The new server is ill, and then it is the run's last sentence that says so.
    scene.other.twist(move |_| Some(ill()));
    let said = scene
        .leave(&[])
        .stopped(&["still deactivated here", &activate]);
    assert_eq!(said.matches("deactivated here").count(), 1, "{said}");
    straight(&scene);
    // What was printed makes it active again, and then nothing of it is said.
    pasted(&scene.dir, &printed(&said, "solarpds activate")).done();
    scene.directory.twist(move |_| Some(ill()));
    let said = scene.leave(&[]).stopped(&["Internal Server Error"]);
    assert!(!said.contains("deactivated"), "{said}");
    straight(&scene);
    scene.leave(&[]).done();
}

/// The directory took the operation and showed it only later, and meanwhile the
/// account was made active here, as was offered.
#[test]
fn an_account_that_is_active_here_after_it_moved_is_put_right_by_what_is_printed() {
    let scene = Scene::going("put-right");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "one", "x", &[]);
    stale(&scene);
    assert!(!scene.leave(&[]).ok);
    let second = scene.leave(&[]).stopped(&["to stay"]);
    pasted(&scene.dir, &printed(&second, "solarpds activate")).done();
    straight(&scene);
    let named = format!("names {} for it by now", scene.other.url);
    let said = scene
        .leave(&[])
        .stopped(&[&named, "this same command again"]);
    pasted(&scene.dir, &printed(&said, "solarpds deactivate")).done();
    scene.leave(&[]).done();
    let so = whereabouts(&scene);
    assert!(!so.here && so.there && so.named_there, "{so:?}");
    assert_eq!(members(&scene.here(), &own), None);
    assert_eq!(notes(&scene.other.store(), &scene.did, &own), ["one"]);
}

/// Whoever cannot sign the move for another reason is not told to deactivate it.
#[test]
fn an_account_that_lives_here_and_whose_identity_is_in_other_hands_is_not_said_to_have_moved() {
    let scene = Scene::going("other-hands");
    let state = scene.directory.state(&scene.did);
    let mut other = state.clone();
    other.rotation_keys = vec![
        solarpds_repo::SigningKey::from_bytes(solarpds_repo::Curve::P256, &[7; 32])
            .unwrap()
            .public()
            .to_did_key(),
    ];
    let prev = scene
        .directory
        .log(&scene.did)
        .last()
        .and_then(solarpds_repo::plc::cid);
    let key = scene.here().plc_rotation_key().unwrap();
    let op = solarpds_repo::plc::sign(&other.operation(prev.as_ref()), &key).unwrap();
    scene.directory.take(&scene.did, op);
    let said = scene.leave(&[]).stopped(&["it cannot sign the move"]);
    assert!(!said.contains("deactivate"), "{said}");
}

/// Another run made the account active again while this one was sending it, and an
/// app wrote something. Nothing is asked between the look and the operation.
#[test]
fn what_is_changed_here_while_it_is_sent_stops_the_move_before_the_directory_is_told() {
    let scene = Scene::going("meanwhile");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "one", "x", &[]);
    let args = scene.out_args();
    let all = Meddler::new(usize::MAX, How::Not);
    let plain = {
        let scene = Scene::going("meanwhile-plain");
        found(&scene.here(), &scene.did, &scene.own(), &[FAR], false);
        write(&scene.here(), &scene.did, &scene.own(), "one", "x", &[]);
        meddled(&scene, &scene.out_args(), &all, &|| ()).done();
        let asked = all.asked.lock().unwrap();
        asked
            .iter()
            .position(|name| name == "POST directory")
            .unwrap()
    };
    let line = |what: &str| format!("solarpds {what} here.db {}", scene.did);
    let sent = "or written to, while it was sent to";
    let stops = |words: &str, meanwhile: &dyn Fn()| {
        // The last answer before the directory is told.
        let last = Meddler::new(plain - 1, How::Overtaken);
        let ran = meddled(&scene, &args, &last, meanwhile);
        ran.stopped(&[words]);
        let so = whereabouts(&scene);
        assert!(!so.named_there && so.here, "{} {so:?}", last.name());
    };
    // It is active, and nothing else has changed.
    stops(sent, &|| {
        pasted(&scene.dir, &line("activate")).done();
    });
    // It is deactivated again by then, with a post more, or with a note in a space.
    std::fs::write(
        scene.dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"a","createdAt":"2026-12-01T01:00:00.000Z"}"#,
    )
    .unwrap();
    stops(sent, &|| {
        let post = line("write") + " create app.bsky.feed.post post.json";
        let all = [line("activate"), post, line("deactivate")];
        pasted(&scene.dir, &all.join(" && ")).done();
    });
    stops("it has been changed here meanwhile", &|| {
        while_active(&scene.here(), &scene.did, || {
            write(&scene.here(), &scene.did, &own, "two", "x", &[]);
        });
    });
    // That repo got there, and nothing was kept of it here.
    scene.leave(&["--replace-space", &own]).done();
    assert_eq!(
        notes(&scene.other.store(), &scene.did, &own),
        ["one", "two"]
    );
    let at = |store: solarpds_store::Store| store.account(&scene.did).unwrap().unwrap().rev;
    assert!(at(scene.here()) <= at(scene.other.store()));
}
