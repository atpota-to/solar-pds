//! Third review of how the moves read back what they sent, at b6445e0: how
//! `send_operation` in crates/cli/src/moving.rs tells a directory that is late from a DID
//! that was changed since, and what `move-in` says after the second (`Sent::Changed` in
//! crates/cli/src/moving/into.rs).
//!
//! It went by whether what the directory showed was the state of the last operation in the
//! log that the run began with, as `plc::state_of` reads that. Two that were only late were
//! called changed, with where the account was as what somebody had made of it:
//!
//! - A DID whose only operation is the first, in the old `create` form. `check_log` reads
//!   that form and `state_of` does not, so there was no state from before to compare with.
//! - A copy of the directory that is one operation further back, as where the DID was
//!   changed a moment before the move.
//!
//! What there is to do went unsaid with that: `move-in` said nothing after `Sent::Changed`,
//! not to wait, and not to run the same command again, which finishes the move. The last
//! test has the same for a DID that was changed since and names this server all the same.
//!
//! Now it goes by the operations that the directory gives back: it is late if they are those
//! that the run began with, or the first few of them. And `move-in` says how to go on after
//! a change too.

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

use common::TempDir;
use mover::{Directory, Pds, Ran, Reply, make_account, now};
use review31_moving::Scene;
use review32_leave::{directory_does, stale, straight, whereabouts};
use solarpds_drisl::{Key, Map, Value};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;

/// Somebody at the other server whose DID has the one operation that it began with, in the
/// form that there was before `plc_operation`.
fn from_the_first_days(name: &str) -> Scene {
    let dir = TempDir::new(name);
    let directory = Directory::start();
    let other = Pds::start(&dir, "other", &directory);
    drop(Store::open(&dir.file("here.db")).unwrap());
    let signing = SigningKey::from_bytes(Curve::K256, &[0x21; 32]).unwrap();
    let rotation = other.store().plc_rotation_key().unwrap();
    let text = |text: &str| Value::Text(text.to_owned());
    let fields = [
        ("type", text("create")),
        ("signingKey", text(&signing.public().to_did_key())),
        ("recoveryKey", text(&rotation.public().to_did_key())),
        ("handle", text("mover.test")),
        ("service", text(&other.url)),
        ("prev", Value::Null),
    ];
    let fields = fields.map(|(name, value)| (Key(name.to_owned()), value));
    let op = Value::Map(Map::from_entries(fields.to_vec()).unwrap());
    let op = plc::sign(&op, &rotation).unwrap();
    let did = plc::did_for_genesis(&op).unwrap();
    let state = plc::check_log(&did, std::slice::from_ref(&op))
        .unwrap()
        .unwrap();
    directory.ledger().begin_as_in_the_first_days(&did, &op);
    let mut doc = Vec::new();
    assert!(plc::document(&did, &state).encode(&mut doc));
    let (kem, handle) = (Some(&[0x33; 32]), Some("mover.test"));
    other
        .store()
        .keep_published_account(&did, &signing, kem, handle, &doc, now())
        .unwrap();
    let stays = make_account(&dir, "here.db", "stays.test", "here.test", &directory);
    Scene {
        dir,
        directory,
        other,
        did,
        stays,
    }
}

/// One more operation for the DID, signed with this store's key.
fn change(directory: &Directory, did: &str, by: &Store, what: impl FnOnce(&mut State)) {
    let log = directory.log(did);
    let mut state = plc::check_log(did, &log).unwrap().unwrap();
    what(&mut state);
    let op = state.operation(plc::cid(log.last().unwrap()).as_ref());
    directory.take(
        did,
        plc::sign(&op, &by.plc_rotation_key().unwrap()).unwrap(),
    );
}

/// The directory takes what it is given, and then answers with the log without the last
/// operation that it had before.
fn further_back(scene: &Scene) {
    let directory = scene.directory.clone();
    let mut old = directory.log(&scene.did);
    old.pop().unwrap();
    let (mut bytes, mut json) = (Vec::new(), Vec::new());
    assert!(Value::Array(old).encode(&mut bytes));
    solarpds_drisl::to_json(&bytes, &mut json).unwrap();
    let mut sent = false;
    scene.directory.twist(move |req| {
        sent |= req.method == "POST";
        Some(match sent && req.method == "GET" {
            true => Reply::of(200, "application/json", json.clone()),
            false => directory_does(&directory, req),
        })
    });
}

/// Nobody changed the DID, and once the directory shows what it took, the same command
/// finishes the move in. That is what is to be said.
#[track_caller]
fn is_told_so_and_finishes(scene: &Scene, ran: &Ran) {
    assert!(!ran.ok, "{}", ran.said);
    straight(scene);
    scene.finish().done();
    assert!(whereabouts(scene).here);
    assert!(!ran.said.contains("changed since"), "{}", ran.said);
    assert!(
        ran.said.contains("run this same command again"),
        "{}",
        ran.said
    );
}

#[test]
fn a_move_in_of_a_did_from_the_first_days_is_told_that_the_directory_is_late() {
    let scene = from_the_first_days("r42-first-days");
    scene.copy().done();
    stale(&scene);
    is_told_so_and_finishes(&scene, &scene.finish());
}

#[test]
fn one_that_lacks_the_last_two_operations_is_late_for_a_move_in() {
    let scene = Scene::coming("r42-back-in");
    change(
        &scene.directory,
        &scene.did,
        &scene.other.store(),
        |state| {
            state.also_known_as.push("at://second.test".to_owned());
        },
    );
    scene.copy().done();
    further_back(&scene);
    is_told_so_and_finishes(&scene, &scene.finish());
}

/// Here it is this server that is named as what it was changed to, below the words that
/// `solarpds activate` is for a directory that still names this server.
#[test]
fn one_that_lacks_the_last_two_operations_is_late_for_a_move_out() {
    let scene = Scene::going("r42-back-out");
    change(&scene.directory, &scene.did, &scene.here(), |state| {
        state.also_known_as.push("at://second.test".to_owned());
    });
    further_back(&scene);
    let ran = scene.leave(&[]);
    assert!(!ran.ok, "{}", ran.said);
    straight(&scene);
    scene.leave(&[]).done();
    assert!(whereabouts(&scene).there);
    assert!(!ran.said.contains("changed since"), "{}", ran.said);
}

/// Whoever has a key of the DID changed something else of it right after the move. It names
/// this server, the account is not active here, and the same command makes it so.
#[test]
fn a_did_that_names_this_server_and_was_changed_since_is_finished_by_what_is_said() {
    let scene = Scene::coming("r42-named-here");
    scene.copy().done();
    let (directory, here) = (scene.directory.clone(), scene.dir.file("here.db"));
    scene.directory.twist(move |req| {
        let answer = directory_does(&directory, req);
        if req.method == "POST" {
            let did = req.nsid.trim_start_matches('/');
            let here = Store::open_existing(&here).unwrap();
            change(&directory, did, &here, |state| {
                state.also_known_as.push("at://second.test".to_owned());
            });
        }
        Some(answer)
    });
    let ran = scene.finish();
    assert!(!ran.ok && !whereabouts(&scene).here, "{}", ran.said);
    let named = scene.directory.endpoint(&scene.did);
    assert_eq!(named, "https://here.test");
    straight(&scene);
    scene.finish().done();
    assert!(whereabouts(&scene).here);
    assert!(
        ran.said.contains("run this same command again"),
        "nothing is said to do: {}",
        ran.said
    );
}
