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
use solarpds_repo::plc;
use solarpds_repo::token::base64url;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Served;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::RepoPath;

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

/// The account is deactivated here already, as by a version of this program from before
/// that did so first, and the run does not get as far as to say what is to become of it.
#[test]
fn whoever_was_left_deactivated_is_told_so_by_whatever_stops_the_next_run() {
    let scene = Scene::going("left-so");
    pasted(
        &scene.dir,
        &format!("solarpds deactivate here.db {}", scene.did),
    )
    .done();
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
    // The new server is ill.
    scene.other.twist(move |_| Some(ill()));
    let said = scene.leave(&[]).stopped(&[&so, &activate]);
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

/// The directory took the operation and shows it only later. Until then the account can be
/// made active nowhere, whoever tries it, and then the same command finishes the move.
#[test]
fn an_account_that_moved_unseen_is_made_active_nowhere_until_it_is_seen() {
    let scene = Scene::going("put-right");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "one", "x", &[]);
    stale(&scene);
    scene.leave(&[]).stopped(&["is inactive here until it is"]);
    scene.leave(&[]).stopped(&["is inactive here until it is"]);
    let activate = format!("solarpds activate here.db {}", scene.did);
    pasted(&scene.dir, &activate).stopped(&["is on its way"]);
    let so = whereabouts(&scene);
    assert!(!so.here && !so.there && so.named_there, "{so:?}");
    straight(&scene);
    scene.leave(&[]).done();
    let so = whereabouts(&scene);
    assert!(!so.here && so.there && so.named_there, "{so:?}");
    assert_eq!(members(&scene.here(), &own), None);
    assert_eq!(notes(&scene.other.store(), &scene.did, &own), ["one"]);
}

/// Whoever calls off a move that is made already is told so, and what is left to do: nobody
/// serves the account until then.
#[test]
fn a_move_out_that_has_landed_is_not_called_off() {
    let scene = Scene::going("too-late-out");
    let accounts = || pasted(&scene.dir, "solarpds accounts here.db").done();
    stale(&scene);
    scene.leave(&[]).stopped(&["is inactive here until it is"]);
    // As long as nobody knows where it is, there is one thing to do and not two.
    let said = accounts();
    says(&said, "`solarpds move-out` is on its way");
    says(&said, "unless the directory has taken it");
    assert!(!said.contains("solarpds activate"), "{said}");
    straight(&scene);
    let args = ["move-out", "here.db", &scene.did, "--close", "--plc"];
    let args = [&args[..], &[&scene.directory.url]].concat();
    let activate = format!("solarpds activate <store> {}", scene.did);
    scene.run(args, &[]).stopped(&[
        "has landed",
        "too late to call off",
        "is active at neither server",
        "without --close finishes it",
        &activate,
    ]);
    let so = whereabouts(&scene);
    assert!(!so.here && !so.there && so.named_there, "{so:?}");
    let said = accounts();
    says(&said, &format!("its DID names {}", scene.other.url));
    says(&said, "If it is not active there");
    scene.leave(&[]).done();
    assert!(whereabouts(&scene).there);
}

/// The other way round it may be active at both.
#[test]
fn a_move_in_that_has_landed_is_not_called_off() {
    let scene = Scene::coming("too-late-in");
    taken_unanswered(&scene);
    let args = ["let-in", "here.db", &scene.did, "--close", "--plc"];
    let args = [&args[..], &[&scene.directory.url]].concat();
    let said = scene.run(args, &[]).stopped(&[
        "has landed",
        "too late to call off",
        "is active here now, and may be so still at the server that it came from",
        "The same `solarpds move-in` once more",
    ]);
    assert!(!said.contains("no door"), "{said}");
    let so = whereabouts(&scene);
    assert!(so.here && so.there, "{so:?}");
    scene.finish().done();
    let so = whereabouts(&scene);
    assert!(so.here && !so.there, "{so:?}");
}

/// What the first run of a `move-in` leaves is no account that is in use, and whoever looks
/// is told what it is and how to be rid of it.
#[test]
fn a_move_in_that_was_begun_is_listed_with_the_way_to_give_it_up() {
    let scene = Scene::coming("begun");
    scene.copy().done();
    let said = pasted(&scene.dir, "solarpds accounts here.db").done();
    let gives_up = format!("solarpds delete-account here.db {}", scene.did);
    says(
        &said,
        "its DID names https://other.test. It was copied here",
    );
    says(&said, &gives_up);
    let gives_up = format!("{gives_up} --yes --plc {}", scene.directory.url);
    pasted(&scene.dir, &gives_up).done();
    scene.copy().done();
    scene.finish().done();
    let said = pasted(&scene.dir, "solarpds accounts here.db").done();
    assert!(!said.contains("was copied here"), "{said}");
}

/// The directory took the operation, a 400 came back for it, and then nobody can be asked:
/// whoever made the account active here again could have it active in two places.
#[test]
fn a_refusal_that_cannot_be_made_sure_of_leaves_the_account_deactivated() {
    let scene = Scene::going("refused-unsure");
    let directory = scene.directory.clone();
    let mut sent = false;
    scene.directory.twist(move |req| {
        let answer = directory_does(&directory, req);
        sent |= req.method == "POST";
        Some(match sent {
            true if req.method == "POST" => Reply::error(400, "InvalidRequest", "so it goes"),
            true => Reply::error(500, "InternalServerError", "Internal Server Error"),
            false => answer,
        })
    });
    let said =
        scene
            .leave(&[])
            .stopped(&["refused", "is inactive here until it is known", "--close"]);
    let so = whereabouts(&scene);
    assert!(!so.here && so.named_there, "{so:?}: {said}");
    straight(&scene);
    scene.leave(&[]).done();
}

/// Somebody with a key of the new server's changed the DID right after the move out: it is
/// said what it names, and not that the directory is late.
#[test]
fn a_did_that_was_changed_since_it_moved_out_is_said_to_be() {
    let scene = Scene::going("changed-since");
    let directory = scene.directory.clone();
    let key = scene.other.store().plc_rotation_key().unwrap();
    scene.directory.twist(move |req| {
        let answer = directory_does(&directory, req);
        if req.method == "POST" {
            let did = req.nsid.trim_start_matches('/');
            let last = directory.log(did).pop().unwrap();
            let mut state = plc::state_of(&last).unwrap();
            state.services[0].1.endpoint = "https://third.example.com".to_owned();
            let next = state.operation(plc::cid(&last).as_ref());
            directory.take(did, plc::sign(&next, &key).unwrap());
        }
        Some(answer)
    });
    let said = scene.leave(&[]).stopped(&[
        "its DID names https://third.example.com by now",
        "has changed it since",
        "is inactive here",
    ]);
    assert!(!said.contains("until it is known"), "{said}");
    assert!(!whereabouts(&scene).here);
}

/// Whoever cannot sign the move for another reason is not told to deactivate it.
#[test]
fn an_account_that_lives_here_and_whose_identity_is_in_other_hands_is_not_said_to_have_moved() {
    let scene = Scene::going("other-hands");
    let state = scene.directory.state(&scene.did);
    let mut other = state.clone();
    other.rotation_keys = vec![
        SigningKey::from_bytes(Curve::P256, &[7; 32])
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

const INVALID: fn() -> Reply = || Reply::error(401, "AuthenticationRequired", "Invalid password");

/// The first run of a move in, and what the second leaves if the directory takes
/// its operation and gives no answer.
fn taken_unanswered(scene: &Scene) {
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(match directory.log(&did).len() {
            1 => reply,
            _ => Reply::error(504, "UpstreamTimeout", "Gateway Timeout"),
        })
    });
    assert!(!scene.finish().ok);
    straight(scene);
}

#[test]
fn a_move_in_that_the_directory_has_taken_is_finished_without_the_old_server() {
    let scene = Scene::coming("alone");
    let own = scene.own();
    found(&scene.other.store(), &scene.did, &own, &[FAR], false);
    write(&scene.other.store(), &scene.did, &own, "one", "x", &[]);
    taken_unanswered(&scene);
    let so = whereabouts(&scene);
    assert!(!so.here && !so.named_there, "{so:?}");
    // Whoever is told that the password is wrong gives the right one.
    scene.other.twist(|_| Some(INVALID()));
    let activate = format!("solarpds activate here.db {}", scene.did);
    let said = scene
        .finish_by_did()
        .stopped(&["Invalid password", &activate]);
    assert!(!whereabouts(&scene).here, "{said}");
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad Gateway")));
    // The directory is ill as well: nothing is known, and nothing is done.
    let directory = scene.directory.clone();
    scene
        .directory
        .twist(|_| Some(Reply::error(500, "InternalServerError", "no")));
    let token = ["--token", "12345-ABCDE"];
    scene
        .run(scene.did_args(), &token)
        .stopped(&["Bad Gateway"]);
    assert!(!whereabouts(&scene).here);
    scene
        .directory
        .twist(move |req| Some(directory_does(&directory, req)));
    let said = scene.finish_by_did().stopped(&[
        "has moved here",
        "what was written to",
        "one thing is left",
        "Run this same command again",
    ]);
    says(&said, &format!("what is here of {own} is"));
    assert!(whereabouts(&scene).here);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
    // It is there again.
    scene.other.straight();
    assert!(whereabouts(&scene).there);
    scene.finish().done();
    assert!(!whereabouts(&scene).there);
}

/// By hand, as is said for one that the old server does not know any more.
#[test]
fn a_move_in_is_finished_by_hand_when_the_old_server_has_no_such_account() {
    let scene = Scene::coming("by-hand");
    taken_unanswered(&scene);
    scene.other.twist(|_| Some(INVALID()));
    let said = scene.finish_by_did().stopped(&["Invalid password"]);
    pasted(&scene.dir, &printed(&said, "solarpds activate")).done();
    assert!(whereabouts(&scene).here);
}

/// As long as the directory names the old server the account is where it was, and
/// the old server's silence changes nothing.
#[test]
fn a_move_in_that_is_not_made_is_not_finished_without_the_old_server() {
    let scene = Scene::coming("not-alone");
    scene.copy().done();
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad Gateway")));
    let said = scene.finish().stopped(&["Bad Gateway"]);
    assert!(!said.contains("has moved here"), "{said}");
    assert!(!whereabouts(&scene).here);
    assert_eq!(scene.directory.log(&scene.did).len(), 1);
}

/// Somebody else who lives here, and has deactivated their account, is not taken
/// for the one who comes.
#[test]
fn whoever_lives_here_and_is_not_active_is_not_made_so_by_a_move_of_another() {
    let scene = Scene::coming("not-them");
    let line = format!("solarpds deactivate here.db {}", scene.stays);
    pasted(&scene.dir, &line).done();
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad Gateway")));
    let said = scene.finish().stopped(&["Bad Gateway"]);
    assert_eq!(active(&scene.here(), &scene.stays), Some(false), "{said}");
}

/// Whoever signs in by an address may be the one whose move is to be finished, or may be
/// somebody else. So that one is named, with what to say if it is, and nothing is done.
/// Somebody who lives here has had that address put into the directory, where it is no name
/// of anybody's, and is not named.
#[test]
fn whoever_gives_a_name_that_the_directory_does_not_know_is_told_which_to_give() {
    let scene = Scene::coming("by-address");
    taken_unanswered(&scene);
    let line = format!("solarpds deactivate here.db {}", scene.stays);
    pasted(&scene.dir, &line).done();
    let mut state = scene.directory.state(&scene.stays);
    state.also_known_as = vec!["at://mover@example.com".to_owned()];
    let log = scene.directory.log(&scene.stays);
    let prev = solarpds_repo::plc::cid(log.last().unwrap()).unwrap();
    let key = scene.here().plc_rotation_key().unwrap();
    let op = solarpds_repo::plc::sign(&state.operation(Some(&prev)), &key).unwrap();
    scene.directory.take(&scene.stays, op);
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad Gateway")));
    let mut args = scene.in_args();
    let name = args.iter().position(|arg| *arg == "mover.test").unwrap();
    args[name] = "mover@example.com";
    let last = ["--token", "12345-ABCDE"];
    let give = format!("--handle {}", scene.did);
    let said = scene.run(args.clone(), &last).stopped(&[&give]);
    assert!(!said.contains(&scene.stays), "{said}");
    assert!(!whereabouts(&scene).here);
    args[name] = &scene.did;
    scene.run(args, &last).stopped(&["has moved here"]);
    assert!(whereabouts(&scene).here);
    assert_eq!(active(&scene.here(), &scene.stays), Some(false));
}

/// Several may be meant: each is named, with the name that the directory has for it if it is
/// one, and nothing of what somebody had put there that is not.
#[test]
fn whoever_may_be_meant_is_named_with_what_the_directory_calls_them() {
    let scene = Scene::coming("one-of");
    let old = scene.other.store();
    taken_unanswered(&scene);
    let third = Pds::start(&scene.dir, "third", &scene.directory);
    let directory = &scene.directory;
    let more = make_account(
        &scene.dir,
        "third.db",
        "third.test",
        "third.test",
        directory,
    );
    let mut args = scene.in_args();
    (args[3], args[5]) = (&third.url, "third.test");
    scene.run(args.clone(), &[]).done();
    scene.run(args.clone(), &["--token", "12345-ABCDE"]).done();
    pasted(&scene.dir, &format!("solarpds deactivate here.db {more}")).done();
    // Both have moves that are not finished, by what is kept here.
    let here = scene.here();
    let doc = old
        .did_doc(&old.account(&scene.did).unwrap().unwrap())
        .unwrap();
    here.set_identity(&more, Some("third.test"), &doc.unwrap(), 1)
        .unwrap();
    let mut state = directory.state(&more);
    state.also_known_as = vec!["at://\u{1b}[2Jthird.test $(reboot)".to_owned()];
    let prev = solarpds_repo::plc::cid(directory.log(&more).last().unwrap()).unwrap();
    let key = here.plc_rotation_key().unwrap();
    let op = solarpds_repo::plc::sign(&state.operation(Some(&prev)), &key).unwrap();
    directory.take(&more, op);

    third.twist(|_| Some(Reply::error(502, "BadGateway", "Bad Gateway")));
    args[5] = "somebody@example.com";
    let named = format!("{} (mover.test)", scene.did);
    for last in [&[][..], &["--token", "x"]] {
        let said = scene.run(args.clone(), last).stopped(&[
            "These are here and active nowhere",
            &named,
            &more,
        ]);
        assert!(
            !said.contains("reboot") && !said.contains('\u{1b}'),
            "{said}"
        );
        assert!(!said.contains("solarpds "), "{said}");
    }
    assert!(!whereabouts(&scene).here);
    assert_eq!(active(&scene.here(), &more), Some(false));
}

/// The directory has the operation already, and the second run is given a key more: the
/// identity does not get it, and that is said.
#[test]
fn a_key_that_comes_too_late_is_said_not_to_be_the_identitys() {
    let scene = Scene::coming("late-key");
    taken_unanswered(&scene);
    let key = SigningKey::from_bytes(Curve::P256, &[7; 32]).unwrap();
    let key = key.public().to_did_key();
    let last = ["--recovery-key", key.as_str(), "--token", "x"];
    let said = scene.run(scene.in_args(), &last).done();
    says(&said, "does not have these rotation keys");
    says(&said, &key);
    assert!(!said.contains("keeps none of these"), "{said}");
    let keys = scene.directory.state(&scene.did).rotation_keys;
    assert!(whereabouts(&scene).here && !keys.contains(&key), "{keys:?}");
}

/// The steps of docs/power.md, "after a copy is put back", for an account that has
/// moved away since the copy was made.
#[test]
fn an_account_that_a_copy_brings_back_is_let_go_of_again_by_the_same_move_out() {
    let scene = Scene::going("copy-back");
    let (own, far) = (scene.own(), scene.far());
    let here = scene.here();
    found(&here, &scene.did, &own, &[&scene.stays], false);
    write(&here, &scene.did, &own, "one", "x", &[b"a picture"]);
    write(&here, &scene.did, &far, "one", "x", &[]);
    drop(here);
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp -r here.db here.db.blobs copy/");
    run("solarpds wake here.db");
    scene.leave(&[]).done();
    run("rm -rf here.db here.db-* here.db.blobs && cp -r copy/. .");
    run("solarpds wake here.db");
    run("solarpds spaces check here.db");
    assert!(whereabouts(&scene).here && whereabouts(&scene).there);
    run(&format!("solarpds deactivate here.db {}", scene.did));
    let said = scene.leave(&[]).done();
    let so = whereabouts(&scene);
    assert!(!so.here && so.there, "{so:?}");
    assert_eq!(members(&scene.here(), &own), None);
    // It was seen to be the same there. In somebody else's nothing was looked at.
    let nowhere = format!("what {} has here in {far} is nowhere else", scene.did);
    says(&said, &nowhere);
    // Whoever has forgotten that step is told of it by the next.
    says(
        &run("solarpds spaces renew here.db --trust-clock"),
        "solarpds deactivate here.db",
    );
    scene.leave(&[]).done();
    // What was changed there since comes home unasked.
    write(&scene.other.store(), &scene.did, &own, "two", "x", &[]);
    scene.copy().done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one", "two"]);
}

#[test]
fn whoever_moves_in_where_they_live_is_given_the_command_that_makes_them_active() {
    let scene = Scene::coming("lives-here");
    scene.copy().done();
    scene.finish().done();
    pasted(
        &scene.dir,
        &format!("solarpds deactivate here.db {}", scene.did),
    )
    .done();
    let said = scene.copy().stopped(&["names this server"]);
    pasted(&scene.dir, &printed(&said, "solarpds move-in")).done();
    assert!(whereabouts(&scene).here);
}

/// It does no harm: what has been written and
/// deleted here since the account came stays as it is, whatever the old server still has.
#[test]
fn nor_does_the_command_that_finishes_a_move_change_what_was_done_here_since() {
    let scene = Scene::coming("lives-here-since");
    let own = scene.own();
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "one", "there", &[]);
    write(&there, &scene.did, &own, "two", "there", &[]);
    scene.copy().done();
    scene.finish().done();
    let here = scene.here();
    let one = format!("{NOTE}/one");
    let gone = SpaceWrite::Delete {
        path: RepoPath::new(&one).unwrap(),
        or_nothing: false,
    };
    let who = here.account(&scene.did).unwrap().unwrap();
    here.space_write(&who, space(&own), &[gone], now())
        .unwrap()
        .unwrap();
    write(&here, &scene.did, &own, "three", "here", &[]);
    let line = format!("solarpds deactivate here.db {}", scene.did);
    pasted(&scene.dir, &line).done();
    let said = scene.copy().stopped(&["This finishes the move"]);
    pasted(&scene.dir, &printed(&said, "solarpds move-in")).done();
    assert!(whereabouts(&scene).here && !whereabouts(&scene).there);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["three", "two"]);
    // Nor with a flag from the day that the account came, which is not taken along.
    pasted(&scene.dir, &line).done();
    let flag = ["--replace-space", own.as_str()];
    let said = scene
        .run(scene.in_args(), &flag)
        .stopped(&["This finishes the move", "--replace-space is left out"]);
    let line = printed(&said, "solarpds move-in");
    assert!(!line.contains(flag[0]), "{line}");
    pasted(&scene.dir, &format!("{line} {}", flag.join(" "))).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["three", "two"]);
}

/// `--replace-space` does nothing in a run that finishes a move, since what is here may be
/// nowhere else. Each run says so before it is left, and what `docs/identity.md` has for
/// it brings it.
#[test]
fn what_is_not_replaced_when_a_move_is_finished_comes_with_another() {
    let scene = Scene::going("replace-later");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&["--without-spaces"]).done();
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[&scene.stays], false);
    write(&there, &scene.did, &own, "two", "while away", &[]);
    let chosen = ["--replace-space", own.as_str()];
    let line = printed(
        &scene.run(scene.in_args(), &chosen).done(),
        "solarpds move-in",
    );
    pasted(&scene.dir, &line).done();
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["two"]);

    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    let left_out = "--replace-space is left out";
    let words = "Invalid identifier or password";
    let mut args = scene.in_args();
    args[5] = &scene.did;
    scene
        .other
        .twist(move |_| Some(Reply::error(401, "AuthenticationRequired", words)));
    scene
        .run(args.clone(), &chosen)
        .stopped(&[words, left_out, &own]);
    straight(&scene);
    let first = scene.run(args, &chosen).stopped(&[left_out, &own]);
    let line = printed(&first, "solarpds move-in");
    assert!(!line.contains(chosen[0]), "{line}");
    let line = format!("{line} {}", chosen.join(" "));
    let last = pasted(&scene.dir, &line).done();
    assert!(last.contains(left_out), "{last}");
    assert!(whereabouts(&scene).here && !whereabouts(&scene).there);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);

    // The two moves that the documents have for it.
    scene.leave(&["--leave-space", &own]).done();
    let first = scene.run(scene.in_args(), &chosen).done();
    pasted(&scene.dir, &printed(&first, "solarpds move-in")).done();
    assert!(whereabouts(&scene).here && !whereabouts(&scene).there);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["two"]);
}

/// Many servers are behind one address, and the directory has another for each of them.
/// Whoever came here from there once is asked nothing about it. Whoever went back and came
/// home again is, and finishes the move with either.
#[test]
fn a_server_behind_another_address_is_not_taken_for_another() {
    let scene = Scene::coming("door");
    taken_unanswered(&scene);
    assert_ne!(scene.other.url, "https://other.test");
    let said = scene.copy().done();
    assert!(!said.contains("https://other.test"), "{said}");
    assert!(whereabouts(&scene).here && !whereabouts(&scene).there);

    // There and back, by the other address.
    let door = Pds::start(&scene.dir, "other", &scene.directory);
    scene.leave(&[]).done();
    let mut args = scene.in_args();
    args[3] = &door.url;
    scene.run(args.clone(), &[]).done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    let before = directory.log(&did).len();
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(if directory.log(&did).len() == before {
            reply
        } else {
            Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
        })
    });
    let last = ["--token", "12345-ABCDE"];
    scene.run(args.clone(), &last).stopped(&["may have taken"]);
    straight(&scene);
    let said = scene.run(args, &[]).done();
    says(&said, "If that is another server");
    says(&said, &format!("--from {}", scene.other.url));
    assert!(whereabouts(&scene).here && !whereabouts(&scene).there);
}

/// A first run brought all of it, and the second is told to leave it there. What was
/// deleted there in between is then live here again, and is named.
#[test]
fn what_an_earlier_run_brought_is_named_when_the_rest_is_left_there() {
    let scene = Scene::coming("brought");
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    // Nothing is written in the one of its own.
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &far, "one", "x", &[]);
    drop(there);
    let named = |said: &str| {
        let line = said
            .lines()
            .find(|line| line.starts_with("what is here of"));
        let line = line.unwrap_or_default();
        assert!(line.contains(&own) && line.contains(&far), "{said}");
    };
    let plain = scene.run(scene.in_args(), &["--without-spaces"]).done();
    assert!(!plain.contains("what is here of"), "{plain}");
    scene.copy().done();
    let again = scene.run(scene.in_args(), &["--without-spaces"]).done();
    named(&again);
    let flags = ["--without-spaces", "--token", "12345-ABCDE"];
    named(&scene.run(scene.in_args(), &flags).done());
}

/// Of the spaces there one is brought, one is asked to be left, one stays deleted
/// here, and one does not come whole.
#[test]
fn how_many_spaces_are_here_is_counted_by_what_is_here() {
    let scene = Scene::going("count");
    let [came, left, gone, broken] =
        ["came", "left", "gone", "broken"].map(|name| room(&scene.did, name));
    found(&scene.here(), &scene.did, &gone, &[FAR], false);
    scene.leave(&[]).done();
    // It is deleted here by a tool that has nothing to do with the move.
    scene.copy().done();
    let here = scene.here();
    while_active(&here, &scene.did, || {
        let hosted = here.hosted_space(space(&gone)).unwrap().unwrap();
        here.space_delete(&hosted, now()).unwrap();
    });
    let there = scene.other.store();
    for uri in [&came, &left, &broken] {
        found(&there, &scene.did, uri, &[FAR], false);
        write(&there, &scene.did, uri, "one", "x", &[]);
    }
    let (pds, ill) = (scene.other.clone(), broken.clone());
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.space.getRepo" && req.asked("space") == ill)
            .then(|| pds.answer(req).cut(60))
    });
    let ran = scene.run(scene.in_args(), &["--leave-space", &left]);
    let said = ran.stopped(&["1 of ", "could not be copied"]);
    says(&said, "has 4 spaces at ");
    says(
        &said,
        ", and 1 of them are here, and 1 are left there, as --leave-space asks: ",
    );
}

/// What an account that has moved away left here is shown as that, and nobody is
/// said to be waiting to hear of it. What it deleted, or has nothing in, is not.
#[test]
fn what_an_account_left_here_is_listed_as_that() {
    let scene = Scene::going("listed");
    let [own, gone, bare] = ["own", "gone", "bare"].map(|name| room(&scene.did, name));
    let far = scene.far();
    let here = scene.here();
    for uri in [&own, &gone, &bare] {
        found(&here, &scene.did, uri, &[FAR], false);
    }
    for uri in [&own, &gone, &far] {
        write(&here, &scene.did, uri, "one", "x", &[]);
    }
    let hosted = here.hosted_space(space(&gone)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    drop(here);
    let list = || pasted(&scene.dir, "solarpds spaces list here.db").done();
    let before = list();
    says(&before, "has still to hear");
    assert!(
        before.contains(&bare) && !before.contains(&gone),
        "{before}"
    );
    scene.leave(&[]).done();
    let after = list();
    let of = |uri: &str| {
        let mut lines = after.lines().skip_while(|line| line.trim() != uri).skip(1);
        lines.next().unwrap_or_default().trim().to_owned()
    };
    assert!(of(&own).starts_with("not a space here any more"), "{after}");
    assert!(of(&far).starts_with("1 record, "), "{after}");
    assert!(!after.contains(&bare) && !after.contains(&gone), "{after}");
    assert!(!after.contains("still to hear"), "{after}");
}

/// A pass is good for one move and for a day. Whoever comes back later is told that, and
/// whether the account is active where it went.
#[test]
fn a_pass_that_is_over_is_told_of_with_the_way_to_another() {
    let scene = Scene::going("pass-over");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    // It moved, and its space is still to be let go of.
    let lists = "com.atproto.space.listSpaces";
    let mut landed = false;
    scene.other.twist(move |req| {
        landed |= req.nsid == "com.atproto.server.activateAccount";
        (req.nsid == lists && landed).then(|| Reply::error(500, "InternalServerError", "no"))
    });
    scene.leave(&[]).stopped(&["has moved, but its spaces"]);
    let refuse = |nsid: &'static str, answer: fn() -> Reply| {
        scene
            .other
            .twist(move |req| (req.nsid == nsid).then(answer));
    };
    let another = format!(
        "`solarpds let-in <store> {} --hostname 127.0.0.1 --new-pass`",
        scene.did
    );
    refuse(SESSION, INVALID);
    let said = scene
        .leave(&[])
        .stopped(&["Invalid password", "and is active there", &another]);
    assert!(!said.contains("may not be active"), "{said}");
    // One that may not look at spaces any more.
    refuse(lists, || {
        Reply::error(403, "Forbidden", "This session is for moving the account")
    });
    scene.leave(&[]).stopped(&["has moved", &another]);
    // A server that is ill is not a matter of the pass.
    refuse(SESSION, || Reply::error(500, "InternalServerError", "no"));
    let said = scene.leave(&[]).stopped(&["is active there"]);
    assert!(!said.contains("--new-pass"), "{said}");
    scene.other.straight();
    scene.leave(&[]).done();
}

/// The first answer of a new server that takes nobody says what is amiss, in words of its
/// own.
#[test]
fn what_a_new_server_asks_for_is_said_in_words_of_the_command() {
    let scene = Scene::going("asks-for");
    let refuse = |name: &'static str, words: &'static str| {
        scene.other.twist(move |req| {
            (req.nsid == "com.atproto.server.createAccount").then(|| Reply::error(400, name, words))
        });
    };
    refuse("InvalidRequest", "Email is required");
    scene.leave(&[]).stopped(&["Give one with --email"]);
    for (name, words) in [
        ("JwtExpired", "jwt expired"),
        ("BadJwt", "The token lives for longer than it may"),
    ] {
        refuse(name, words);
        scene
            .leave(&[])
            .stopped(&["the clock of one of the two machines"]);
    }
}

/// With an app password much can be read and nothing can be moved. That is said at once.
#[test]
fn an_app_password_is_refused_before_anything_is_copied() {
    let scene = Scene::coming("app-password");
    let did = scene.did.clone();
    scene.other.twist(move |req| {
        let claims = base64url(br#"{"scope":"com.atproto.appPass","exp":1}"#);
        (req.nsid == SESSION).then(|| {
            Reply::json(&serde_json::json!({
                "did": did, "handle": "mover.test", "accessJwt": format!("e30.{claims}.c2ln"),
                "refreshJwt": "refresh", "active": true,
            }))
        })
    });
    scene.copy().stopped(&[
        "an app password",
        "the account's own password",
        "Nothing was copied",
    ]);
    assert!(scene.here().account(&scene.did).unwrap().is_none());
    assert_eq!(scene.other.asked("com.atproto.sync.getRepo"), 0);
}

/// A slip in the name of this server is seen before the code from the mail is spent.
#[test]
fn what_a_did_is_to_say_is_shown_before_it_is_signed() {
    let scene = Scene::coming("shown-first");
    let served = |address: &str| {
        let directory = scene.directory.url.clone();
        let address = address.to_owned();
        let served = Served { address, directory };
        scene.here().serve_as(&served).unwrap();
    };
    served("https://here.test");
    let said = scene.copy().done();
    says(
        &said,
        "is to say this then: handle mover.test, server https://here.test, rotation",
    );
    let ours = scene
        .here()
        .plc_rotation_key()
        .unwrap()
        .public()
        .to_did_key();
    says(&said, &ours);
    assert!(!said.contains("SO FAR"), "{said}");
    served("https://hare.test");
    for ran in [scene.copy(), scene.finish()] {
        says(&ran.done(), "HAS GONE BY https://hare.test SO FAR");
    }
}
