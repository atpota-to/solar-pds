//! Second review of how `move-in` and `move-out` read back what they sent, at 4ff460e:
//! `read_back` and `send_operation` in crates/cli/src/moving.rs, and what is said once it
//! stopped there. All of these failed then, and hold since.
//!
//! Two of them went through, or were told better, before the reading back was waited for:
//!
//! - A directory that takes eleven seconds for each answer. It was read with the ordinary
//!   limits, thirty seconds for an answer that is late, and then with those of
//!   `plc_directory::find`, ten for all of it. So each of the five looks gave up, and the
//!   move stopped after the one step that cannot be taken back. After `move-out` the account
//!   was active nowhere then. The moves have the ordinary limits again.
//! - A DID that somebody with a recovery key changed right after the move. It was said that
//!   the directory gives back something else, and then that it does not show the operation
//!   yet, which it does, with one more after it, and that waiting helps, which it does not.
//!   Now it is said again what the directory names.
//!
//! Two were so before, and were what the mends left out:
//!
//! - `move-out` said of a directory that is late that it names the new server, in the same
//!   breath as that it does not show it yet. Run again while it was still late, it offered
//!   `solarpds activate`, which made the account active here though its DID names the
//!   other server. Now it offers that only if the directory still names this server after
//!   an hour.
//! - A refusal was believed at once, though something in between may have sent the operation
//!   twice, which `create-account` allowed for by then. If the directory was late as well, the
//!   account was made active here again. Now the directory is asked first, as after a yes.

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

use mover::Reply;
use review31_moving::Scene;
use review32_leave::{directory_does, stale, whereabouts};
use solarpds_drisl::Value;
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};
use std::time::Duration;

/// Has each answer about a DID take eleven seconds once an operation was sent.
fn slow(scene: &Scene) {
    let directory = scene.directory.clone();
    let mut sent = false;
    scene.directory.twist(move |req| {
        sent |= req.method == "POST";
        if sent && req.method == "GET" {
            std::thread::sleep(Duration::from_secs(11));
        }
        Some(directory_does(&directory, req))
    });
}

#[test]
fn a_move_in_goes_through_with_a_slow_directory() {
    let scene = Scene::coming("r41-slow-in");
    scene.copy().done();
    slow(&scene);
    let ran = scene.finish();
    let so = whereabouts(&scene);
    assert!(ran.ok && so.here && !so.there, "{so:?}: {}", ran.said);
}

#[test]
fn a_move_out_goes_through_with_a_slow_directory() {
    let scene = Scene::going("r41-slow-out");
    slow(&scene);
    let ran = scene.leave(&[]);
    let so = whereabouts(&scene);
    assert!(ran.ok && !so.here && so.there, "{so:?}: {}", ran.said);
}

#[test]
fn what_was_changed_since_is_not_called_late() {
    let scene = Scene::coming("r41-since");
    let recovery = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    let its = recovery.public().to_did_key();
    scene.copy().done();
    let directory = scene.directory.clone();
    scene.directory.twist(move |req| {
        let answer = directory_does(&directory, req);
        if req.method == "POST" {
            let did = req.nsid.trim_start_matches('/');
            let last = directory.log(did).pop().unwrap();
            let mut state = plc::state_of(&last).unwrap();
            state.services[0].1.endpoint = "https://third.example.com".to_owned();
            let next = state.operation(plc::cid(&last).as_ref());
            directory.take(did, plc::sign(&next, &recovery).unwrap());
        }
        Some(answer)
    });
    let more = ["--token", "12345-ABCDE", "--recovery-key", &its];
    let ran = scene.run(scene.in_args(), &more);
    let at = scene.directory.endpoint(&scene.did);
    assert_eq!(at, "https://third.example.com");
    assert!(!ran.ok, "{}", ran.said);
    assert!(!ran.said.contains("does not show it yet"), "{}", ran.said);
    // Nor is it said to wait.
    assert!(!ran.said.contains("a few minutes"), "{}", ran.said);
    assert!(ran.said.contains("names https://third.example.com now"));
    let so = whereabouts(&scene);
    assert!(so.there, "the old server was told: {so:?}");
}

#[test]
fn a_move_out_says_nothing_untrue_of_a_directory_that_is_late() {
    let scene = Scene::going("r41-late-out");
    stale(&scene);
    let first = scene.leave(&[]).stopped(&["does not show it yet"]);
    let names = format!("took the operation and names {}", scene.other.url);
    let second = scene.leave(&[]).stopped(&["refused"]);
    let stay = format!("`solarpds activate here.db {}` to stay", scene.did);
    let mut untrue = Vec::new();
    if first.contains(&names) {
        untrue.push(format!("it does not show it yet: {first}"));
    }
    if second.contains(&stay) {
        scene
            .run(
                vec!["activate", "here.db", &scene.did],
                &["--plc", &scene.directory.url],
            )
            .done();
        let so = whereabouts(&scene);
        assert!(so.here && so.named_there, "{so:?}");
        untrue.push(format!("that leaves it so, {so:?}: {second}"));
    }
    assert!(untrue.is_empty(), "{}", untrue.join("\n"));
}

/// It comes twice, the second is refused, and that is what the program hears. The first
/// answer after that is still the old one.
#[test]
fn a_refusal_is_not_believed_at_once() {
    let scene = Scene::going("r41-refused");
    let directory = scene.directory.clone();
    let mut old = None;
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            let did = req.nsid.trim_start_matches('/');
            old = Some(Value::Array(directory.log(did)));
            directory_does(&directory, req);
        } else if let Some(old) = old.take() {
            let (mut bytes, mut out) = (Vec::new(), Vec::new());
            assert!(old.encode(&mut bytes));
            solarpds_drisl::to_json(&bytes, &mut out).unwrap();
            return Some(Reply::of(200, "application/json", out));
        }
        Some(directory_does(&directory, req))
    });
    let ran = scene.leave(&[]);
    let so = whereabouts(&scene);
    assert!(so.named_there, "{so:?}: {}", ran.said);
    assert!(!so.here, "{so:?}: {}", ran.said);
}
