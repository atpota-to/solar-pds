//! Review of the last mends: what `send_operation` makes of a directory that answers with
//! something other than the log that the run began with and what was sent.
//!
//! An account that goes back to where it was before has had the very state that is wanted
//! now. A directory that refused the operation, and then answered from a copy that lacked the
//! last one from before, was taken to have done what was asked: the account was made active
//! at the new server and deactivated at the old one, which the directory still named. What
//! has nothing but operations from before is no answer now, whatever they say.
//!
//! A copy that shows one which a recovery has made void since cannot be told from a change,
//! as the directory leaves such operations out. So the words name both, and what is said to
//! do is right for both.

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

use mover::{Directory, Reply};
use review31_moving::Scene;
use review32_leave::{directory_does, straight, whereabouts};
use solarpds_drisl::Value;
use solarpds_repo::plc;

/// From when it is sent something, which it takes or refuses, the directory gives this log.
fn shows(directory: &Directory, late: Vec<Value>, refuse: bool) {
    let at = directory.clone();
    let (mut bytes, mut json) = (Vec::new(), Vec::new());
    assert!(Value::Array(late).encode(&mut bytes));
    solarpds_drisl::to_json(&bytes, &mut json).unwrap();
    let mut sent = false;
    directory.twist(move |req| {
        sent |= req.method == "POST";
        Some(match (sent && req.method == "GET", req.method == "POST") {
            (true, _) => Reply::of(200, "application/json", json.clone()),
            (_, true) if refuse => Reply::error(429, "RateLimit", "Too many requests"),
            _ => directory_does(&at, req),
        })
    });
}

/// The DID was taken back a moment before the move: the log has the first operation and one
/// that made the second void. A copy of the directory from before that shows the second.
#[test]
fn a_copy_from_before_something_was_made_void_is_late() {
    let scene = Scene::coming("r42l-void");
    let key = scene.other.store().plc_rotation_key().unwrap();
    let first = scene.directory.log(&scene.did);
    let next = |name: &str| {
        let mut state = plc::check_log(&scene.did, &first).unwrap().unwrap();
        state.also_known_as.push(format!("at://{name}.test"));
        let op = state.operation(plc::cid(&first[0]).as_ref());
        plc::sign(&op, &key).unwrap()
    };
    let (void, stands) = (next("void"), next("stands"));
    scene.directory.take(&scene.did, stands);
    scene.copy().done();
    shows(&scene.directory, vec![first[0].clone(), void], false);
    let ran = scene.finish();
    assert!(!ran.ok);
    straight(&scene);
    scene.finish().done();
    assert!(whereabouts(&scene).here);
    assert!(
        ran.said.contains("run this same command again"),
        "{}",
        ran.said
    );
    assert!(
        ran.said.contains("the PLC directory is a little late"),
        "{}",
        ran.said
    );
}

/// It was at the other server, came here, and goes back. The directory refuses, and answers
/// with the log from before it came here, whose last says word for word what is wanted.
#[test]
fn what_it_was_before_is_not_what_was_sent() {
    let scene = Scene::coming("r42l-home");
    // As the other server has it: named by the address that it answers at.
    let log = scene.directory.log(&scene.did);
    let mut state = plc::check_log(&scene.did, &log).unwrap().unwrap();
    for (_, service) in &mut state.services {
        service.endpoint = scene.other.url.clone();
    }
    let op = state.operation(plc::cid(&log[0]).as_ref());
    let key = scene.other.store().plc_rotation_key().unwrap();
    scene
        .directory
        .take(&scene.did, plc::sign(&op, &key).unwrap());
    scene.copy().done();
    scene.finish().done();
    assert!(whereabouts(&scene).here);
    let before = scene.directory.log(&scene.did)[..2].to_vec();
    shows(&scene.directory, before, true);
    let ran = scene.leave(&["--replace-posts"]);
    let at = whereabouts(&scene);
    assert!(!ran.ok && !at.there, "{at:?} {}", ran.said);
}

/// Ended by whoever has a key, right after it was taken.
#[test]
fn a_did_that_was_ended_since() {
    let scene = Scene::coming("r42l-ended");
    scene.copy().done();
    let (directory, here) = (scene.directory.clone(), scene.dir.file("here.db"));
    scene.directory.twist(move |req| {
        let answer = directory_does(&directory, req);
        if req.method == "POST" {
            let did = req.nsid.trim_start_matches('/');
            let here = solarpds_store::Store::open_existing(&here).unwrap();
            let log = directory.log(did);
            let prev = plc::cid(log.last().unwrap()).unwrap();
            let end = solarpds_drisl::from_json(
                format!(r#"{{"type":"plc_tombstone","prev":"{prev}"}}"#).as_bytes(),
            )
            .unwrap();
            directory.take(
                did,
                plc::sign(&end, &here.plc_rotation_key().unwrap()).unwrap(),
            );
        }
        Some(answer)
    });
    let ran = scene.finish();
    let again = scene.finish();
    assert!(
        !ran.ok && ran.said.contains("The DID names no server"),
        "{}",
        ran.said
    );
    assert!(
        !again.ok && again.said.contains("tombstoned"),
        "{}",
        again.said
    );
}

/// An empty list, and answers that end with an error: nothing is called changed.
#[test]
fn an_empty_list_is_not_a_change() {
    let scene = Scene::coming("r42l-empty");
    scene.copy().done();
    shows(&scene.directory, Vec::new(), false);
    let ran = scene.finish();
    assert!(
        !ran.ok && !ran.said.contains("changed since"),
        "{}",
        ran.said
    );
    straight(&scene);
    scene.finish().done();
    assert!(whereabouts(&scene).here);
}

/// The same the other way: it was here, went to the other server, and comes back.
#[test]
fn what_it_was_before_is_not_what_was_sent_for_a_move_in_either() {
    let scene = Scene::going("r42l-home-in");
    scene.leave(&[]).done();
    assert!(whereabouts(&scene).there);
    scene.copy();
    let log = scene.directory.log(&scene.did);
    shows(&scene.directory, log[..log.len() - 1].to_vec(), true);
    let ran = scene.finish();
    let at = whereabouts(&scene);
    assert!(!ran.ok && !at.here, "{at:?} {}", ran.said);
}
