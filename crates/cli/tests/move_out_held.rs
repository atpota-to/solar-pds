//! What a `move-out` does to the account that it takes along, while it is on its way: it is in
//! use here until the last of it is sent, nothing that was written here is lost, and whatever
//! cuts the run short, nothing has to be put right by hand. And what `--close` does.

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
use serde_json::json;
use solarpds_drisl::from_json;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Error, Maker, RUN_MICROS, RecordWrite, Store, Why, WriteError};
use std::sync::{Arc, Mutex};

const IMPORT: &str = "com.atproto.repo.importRepo";
const POSTS: &str = "app.bsky.feed.post";
const THERE: Where = Where {
    here: false,
    there: true,
    named_there: true,
};

/// An app posts something here; says why, if it cannot.
fn posts(store: &Store, did: &str, rkey: &str) -> Result<(), WriteError> {
    let post = json!({"$type": POSTS, "text": rkey, "createdAt": "2026-12-26T01:00:00.000Z"});
    let mut record = Vec::new();
    let post = from_json(post.to_string().as_bytes()).unwrap();
    assert!(post.encode(&mut record));
    let one = RecordWrite::Create {
        collection: POSTS,
        rkey,
        record: &record,
    };
    store.write(did, &[one], now()).map(|_| ())
}

/// And prefers something.
fn prefers(store: &Store, did: &str, what: &str) -> Result<(), Error> {
    let who = store.account(did).unwrap().unwrap();
    let all = json!([{"$type": "app.bsky.actor.defs#adultContentPref", "what": what}]);
    let mut bytes = Vec::new();
    let all = from_json(all.to_string().as_bytes()).unwrap();
    assert!(all.encode(&mut bytes));
    store.set_preferences(&who, &bytes)
}

/// Whether a post was refused because the account is going.
fn is_no(why: &WriteError) -> bool {
    matches!(
        why,
        WriteError::Store(Error::NoWrites(_)) | WriteError::Deactivated
    )
}

fn posted(store: &Store, did: &str) -> Vec<String> {
    let who = store.account(did).unwrap().unwrap();
    let mut keys = Vec::new();
    let mut take = |rkey: &str| {
        keys.push(rkey.to_owned());
        true
    };
    store
        .list_records(&who, POSTS, None, false, usize::MAX, |rkey, _, _| {
            take(rkey)
        })
        .unwrap();
    keys
}

fn kept(store: &Store, did: &str) -> Option<Maker> {
    let operation = store.before(did).unwrap().operation;
    operation.map(|kept| kept.maker)
}

/// Why nothing can be written here at a time, if so.
fn no_writes(store: &Store, did: &str, time: u64) -> Option<Why> {
    store.no_writes(did, time).unwrap().map(|no| no.why)
}

/// An app that writes at every request of a move, in public, in a space and in the
/// preferences, is either refused or has it at the new server in the end.
#[test]
fn whatever_was_taken_here_while_the_account_goes_goes_along() {
    let scene = Scene::going("goes-along");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "one", "x", &[]);
    let (taken, refused) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(0)));
    let db = scene.dir.file("here.db");
    let app = {
        let (did, taken, refused) = (scene.did.clone(), taken.clone(), refused.clone());
        move || {
            let store = Store::open_existing(&db).unwrap();
            let n = taken.lock().unwrap().len() + *refused.lock().unwrap();
            let key = format!("at-{n}");
            match posts(&store, &did, &key) {
                Ok(()) => {
                    prefers(&store, &did, &key).unwrap();
                    write(&store, &did, &own, &key, "x", &[]);
                    taken.lock().unwrap().push(key);
                }
                Err(why) => {
                    assert!(is_no(&why), "{why}");
                    // Nobody is signed in to one that has left.
                    if !matches!(why, WriteError::Deactivated) {
                        let why = prefers(&store, &did, &key).unwrap_err();
                        assert!(matches!(why, Error::NoWrites(_)), "{why}");
                    }
                    *refused.lock().unwrap() += 1;
                }
            }
        }
    };
    let app = Arc::new(app);
    let (other, at) = (scene.other.clone(), app.clone());
    scene.other.twist(move |req| {
        at();
        Some(other.answer(req))
    });
    let (directory, at) = (scene.directory.clone(), app);
    scene.directory.twist(move |req| {
        at();
        Some(directory.answer(req))
    });
    let said = scene.leave(&[]).done();
    straight(&scene);
    assert_eq!(whereabouts(&scene), THERE, "{said}");
    let taken = taken.lock().unwrap().clone();
    assert!(taken.len() > 5 && *refused.lock().unwrap() > 5, "{taken:?}");
    let there = scene.other.store();
    let mut all = posted(&there, &scene.did);
    all.sort();
    let mut wanted = taken.clone();
    wanted.sort();
    assert_eq!(all, wanted, "{said}");
    let last = format!("{:?}", taken.last().unwrap()).replace('"', "");
    let who = there.account(&scene.did).unwrap().unwrap();
    let preferences = there.preferences(&who).unwrap().unwrap();
    assert!(String::from_utf8_lossy(&preferences).contains(&last));
    let mut noted = notes(&there, &scene.did, &scene.own());
    noted.sort();
    wanted.push("one".into());
    assert_eq!(noted, wanted);
}

/// A run that is killed before anything is signed leaves nothing to be put right: writes are
/// taken again within the hour, whether or not anybody does anything.
#[test]
fn a_run_that_is_cut_short_is_over_by_itself_within_the_hour() {
    let scene = Scene::going("cut-short");
    let all = Meddler::new(usize::MAX, How::Not);
    let plain = Scene::going("cut-short-plain");
    meddled(&plain, &plain.out_args(), &all, &|| ()).done();
    let asked = all.asked.lock().unwrap().clone();
    let sent = asked.iter().position(|it| it == "POST directory").unwrap();

    let killed = Meddler::new(sent - 1, How::KillAfter);
    meddled(&scene, &scene.out_args(), &killed, &|| ());
    let here = scene.here();
    assert!(whereabouts(&scene).here);
    assert_eq!(kept(&here, &scene.did), None);
    let why = no_writes(&here, &scene.did, now());
    assert_eq!(why, Some(Why::MoveOut));
    assert!(is_no(&posts(&here, &scene.did, "no").unwrap_err()));
    assert_eq!(no_writes(&here, &scene.did, now() + RUN_MICROS), None);
    // Or at once, if it is said.
    let close = ["--close", "--plc", &scene.directory.url];
    let mut args = vec!["move-out", "here.db", &scene.did];
    args.extend(close);
    scene.run(args.clone(), &[]).done();
    posts(&here, &scene.did, "yes").unwrap();
    says(&scene.run(args, &[]).done(), "no move of");
    // And the next goes on with what is there.
    scene.leave(&[]).done();
    assert_eq!(posted(&scene.other.store(), &scene.did), ["yes"]);
    assert_eq!(whereabouts(&scene), THERE);
}

/// While the last of it is sent it is one run that sends it. Whichever began last goes on.
#[test]
fn of_two_runs_at_once_the_later_one_moves_the_account() {
    let scene = Scene::going("two-at-once");
    let all = Meddler::new(usize::MAX, How::Not);
    let plain = Scene::going("two-at-once-plain");
    meddled(&plain, &plain.out_args(), &all, &|| ()).done();
    let asked = all.asked.lock().unwrap().clone();
    let sent = asked.iter().position(|it| it == "POST directory").unwrap();

    let first = Meddler::new(sent - 1, How::Overtaken);
    let ran = meddled(&scene, &scene.out_args(), &first, &|| {
        // It holds the writes back, and gets no further.
        let store = scene.here();
        store
            .hold_writes(&scene.did, &[7; 16], false, now())
            .unwrap();
    });
    ran.stopped(&["another move-out of"]);
    assert_eq!(scene.directory.log(&scene.did).len(), 1);
    assert_eq!(kept(&scene.here(), &scene.did), None);
    // What the later one holds stays held.
    let why = no_writes(&scene.here(), &scene.did, now());
    assert_eq!(why, Some(Why::MoveOut));
}

/// `--close` with the operation on its way: the directory is sent one that says what was so
/// before, and the account is active here again.
#[test]
fn what_is_on_its_way_is_taken_back() {
    let scene = Scene::going("taken-back");
    let directory = scene.directory.clone();
    // Nothing that is sent gets there.
    scene.directory.twist(move |req| {
        (req.method == "POST").then(|| {
            let _ = &directory;
            Reply::error(502, "BadGateway", "Bad Gateway")
        })
    });
    let said = scene.leave(&[]).stopped(&["is inactive here until it is"]);
    let here = scene.here();
    assert_eq!(kept(&here, &scene.did), Some(Maker::MoveOut));
    assert!(!whereabouts(&scene).here);
    // It cannot be taken back while nothing gets there, and that is said.
    let mut quoted = said.split('`');
    let line = quoted.find(|it| it.starts_with("solarpds move-out here.db"));
    let line = line.unwrap();
    assert!(line.contains("--close"), "{line}");
    pasted(&scene.dir, line).stopped(&["Try it again later"]);
    assert!(!whereabouts(&scene).here);
    straight(&scene);
    pasted(&scene.dir, line).done();
    assert_eq!(kept(&here, &scene.did), None);
    let so = whereabouts(&scene);
    assert!(so.here && !so.there && !so.named_there, "{so:?}");
    posts(&here, &scene.did, "again").unwrap();
    // It goes when it is to go.
    scene.leave(&[]).done();
    assert_eq!(whereabouts(&scene), THERE);
    assert_eq!(posted(&scene.other.store(), &scene.did), ["again"]);
}

/// If the directory never says anything again, it is let go of here all the same if that is
/// asked for, and what that means is said.
#[test]
fn what_cannot_be_taken_back_is_forgotten_only_if_that_is_said() {
    let scene = Scene::going("forgotten");
    let ill = || Reply::error(502, "BadGateway", "Bad Gateway");
    scene
        .directory
        .twist(move |req| (req.method == "POST").then(ill));
    assert!(!scene.leave(&[]).ok);
    let mut args = vec!["move-out", "here.db", &scene.did, "--close"];
    args.extend(["--plc", &scene.directory.url]);
    assert!(!scene.run(args.clone(), &[]).ok);
    let said = scene.run(args, &["--forget"]).done();
    says(&said, "Whoever has it can still send it");
    assert_eq!(kept(&scene.here(), &scene.did), None);
    assert!(!whereabouts(&scene).here);
    // Nor does it go without the other.
    let args = vec!["move-out", "here.db", &scene.did, "--forget"];
    scene
        .run(args, &[])
        .stopped(&["--forget goes with --close"]);
}

/// The directory says no in plain words, and takes the one that makes sure of it: nothing has
/// moved, and the account is here as it was, with no more to do.
#[test]
fn an_account_whose_move_the_directory_refuses_is_here_as_it_was() {
    let scene = Scene::going("refused");
    let there = scene.other.url.clone();
    scene.directory.twist(move |req| {
        let names = String::from_utf8_lossy(&req.body).contains(&there);
        (req.method == "POST" && names).then(|| Reply::error(400, "InvalidRequest", "not that"))
    });
    let said = scene
        .leave(&[])
        .stopped(&["not that", "Nothing has moved", "is active here"]);
    let so = whereabouts(&scene);
    assert!(so.here && !so.there && !so.named_there, "{so:?}: {said}");
    assert_eq!(kept(&scene.here(), &scene.did), None);
    posts(&scene.here(), &scene.did, "again").unwrap();
    straight(&scene);
    scene.leave(&[]).done();
    assert_eq!(posted(&scene.other.store(), &scene.did), ["again"]);
}

/// The operation is on the disk before it is sent. So a run that hears nothing of it goes on
/// with that one, and makes no second.
#[test]
fn the_same_operation_is_sent_again_until_it_is_known_what_became_of_it() {
    let scene = Scene::going("sent-again");
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = sent.clone();
    let ill = || Reply::error(502, "BadGateway", "Bad Gateway");
    scene.directory.twist(move |req| {
        (req.method == "POST").then(|| {
            seen.lock().unwrap().push(req.body.clone());
            ill()
        })
    });
    scene.leave(&[]).stopped(&["goes on with it"]);
    scene.leave(&[]).stopped(&["goes on with it"]);
    let sent = sent.lock().unwrap().clone();
    assert!(sent.len() == 2 && sent[0] == sent[1], "{}", sent.len());
    straight(&scene);
    let asked = scene.other.asked(IMPORT);
    says(&scene.leave(&[]).done(), "has landed");
    assert_eq!(whereabouts(&scene), THERE);
    // The repo was not sent again for that.
    assert!(asked > 0 && scene.other.asked(IMPORT) == 0);
    let last = scene.directory.log(&scene.did);
    assert_eq!(last.len(), 2);
}

/// Whoever has no key above this server's has no way back from a move: the new server's key
/// takes the place of the one here. That takes a yes before anything is asked for there.
#[test]
fn a_move_that_nobody_could_take_back_takes_a_yes() {
    let scene = Scene::going("no-way-back");
    let args: Vec<&str> = scene.out_args();
    let args: Vec<&str> = args.into_iter().filter(|arg| *arg != "--yes").collect();
    scene.run(args.clone(), &[]).stopped(&[
        "has no recovery key above this server's",
        "nobody can take the move back",
        "`solarpds plc key <key-file>`",
        "--recovery-key <did:key>",
        "nothing was changed",
        "is active here",
    ]);
    assert_eq!(scene.other.asked("com.atproto.server.createAccount"), 0);
    assert!(whereabouts(&scene).here);
    // With one there is nothing to ask.
    let mine = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    let mine = mine.public().to_did_key();
    let mut change = vec!["plc", "change", "here.db", &scene.did];
    change.extend(["--recovery-key", &mine, "--plc", &scene.directory.url]);
    scene.run(change, &[]).done();
    let said = scene.run(args, &[]).done();
    assert!(!said.contains("no recovery key"), "{said}");
    assert_eq!(whereabouts(&scene), THERE);
    assert_eq!(scene.directory.state(&scene.did).rotation_keys[0], mine);
}
