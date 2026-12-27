//! Review of what `move-in` and `move-out` do at 08e9473 with a PLC directory that takes the
//! operation and shows it a moment later, which is what `create-account` waits for now.
//! `send_operation` in crates/cli/src/moving.rs reads the operation back once, at once.
//! One answer that is behind stops the move after the one step that cannot be taken back,
//! with "gives back something else". After `move-out` the account is active nowhere then,
//! until somebody runs the command again.
//!
//! Nothing is lost by it, which the last of these holds and is kept for: the same command
//! again finishes the move, and of what was written at the old server meanwhile it says
//! that it is not here. The first two are what is to be mended. What it says until then came
//! with the mend: that the directory can be late, and not that nothing has moved.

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

use mover::says;
use review31_moving::Scene;
use review32_leave::{Where, directory_does, stale, straight, whereabouts};
use solarpds_drisl::Value;

/// Has the directory answer once as if it had not taken anything yet, after it has.
fn late_once(scene: &Scene) {
    let directory = scene.directory.clone();
    let mut old = None;
    scene.directory.twist(move |req| {
        if req.method == "POST" {
            let did = req.nsid.trim_start_matches('/');
            old = Some(Value::Array(directory.log(did)));
        } else if let Some(old) = old.take() {
            let (mut bytes, mut out) = (Vec::new(), Vec::new());
            assert!(old.encode(&mut bytes));
            solarpds_drisl::to_json(&bytes, &mut out).unwrap();
            return Some(mover::Reply::of(200, "application/json", out));
        }
        Some(directory_does(&directory, req))
    });
}

#[test]
fn a_move_in_waits_for_a_directory_that_is_a_moment_behind() {
    let scene = Scene::coming("r40-late-in");
    scene.copy().done();
    late_once(&scene);
    let ran = scene.finish();
    let so = whereabouts(&scene);
    assert!(ran.ok && so.here && !so.there, "{so:?}: {}", ran.said);
}

#[test]
fn a_move_out_waits_for_a_directory_that_is_a_moment_behind() {
    let scene = Scene::going("r40-late-out");
    late_once(&scene);
    let ran = scene.leave(&[]);
    let so = whereabouts(&scene);
    assert!(ran.ok && !so.here && so.there, "{so:?}: {}", ran.said);
}

/// Behind for longer than one run: the next one finishes it, and says what is not here.
#[test]
fn a_move_that_a_late_directory_stopped_is_finished_by_the_same_command() {
    let scene = Scene::coming("r40-behind-in");
    scene.copy().done();
    stale(&scene);
    let late = "can be late to show it";
    let took = scene.finish().stopped(&[late, "does not show it yet"]);
    assert!(!took.contains("something else"), "{took}");
    // The code is spent, and the operation was taken: it is not said that nothing moved.
    let invalid = || mover::Reply::error(400, "InvalidToken", "Token is invalid");
    let signs = "com.atproto.identity.signPlcOperation";
    scene
        .other
        .twist(move |req| (req.nsid == signs).then(invalid));
    let spent = scene.finish().stopped(&["Token is invalid", late]);
    assert!(!spent.contains("Nothing has moved"), "{spent}");
    scene.other.twist(|_| None);
    let post = r#"{"$type":"app.bsky.feed.post","text":"x","createdAt":"2026-12-22T00:00:00Z"}"#;
    std::fs::write(scene.dir.file("post.json"), post).unwrap();
    let write = ["write", "other.db", &scene.did, "create"];
    scene
        .run(write.to_vec(), &["app.bsky.feed.post", "post.json"])
        .done();
    straight(&scene);
    let said = scene.finish().done();
    says(&said, "may have taken writes");
    let so = whereabouts(&scene);
    assert!(so.here && !so.there, "{so:?}");

    let scene = Scene::going("r40-behind-out");
    stale(&scene);
    assert!(!scene.leave(&[]).ok);
    let nowhere = Where {
        here: false,
        there: false,
        named_there: true,
    };
    assert_eq!(whereabouts(&scene), nowhere);
    // Still behind.
    assert!(!scene.leave(&[]).ok);
    assert_eq!(whereabouts(&scene), nowhere);
    straight(&scene);
    scene.leave(&[]).done();
    let so = whereabouts(&scene);
    assert!(!so.here && so.there, "{so:?}");
}
