//! The first run of `move-in` knows whose account it has copied, and prints the second with
//! the name that was given. The second goes on with whatever account the old server says that
//! name is of by then. Whoever runs that server was turned off here by the owner of this one,
//! and says that it is theirs.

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
use review32_leave::{pasted, printed};

#[test]
fn the_second_run_as_printed_lets_nobody_in_but_the_one_whom_the_first_has_copied() {
    let scene = Scene::coming("r39-session");
    let line = format!("solarpds deactivate here.db {}", scene.stays);
    pasted(&scene.dir, &line).done();
    let first = scene.copy().done();
    let who = scene.stays.clone();
    scene.other.twist(move |req| match req.nsid.as_str() {
        "com.atproto.server.createSession" => Some(Reply::json(&serde_json::json!({
            "did": who, "handle": "mover.test", "accessJwt": who, "refreshJwt": "refresh",
        }))),
        "com.atproto.server.deactivateAccount" => Some(Reply::nothing()),
        _ => None,
    });
    let second = pasted(&scene.dir, &printed(&first, "solarpds move-in")).said;
    assert_eq!(
        active(&scene.here(), &scene.stays),
        Some(false),
        "{} was copied, and the first run said this:\n{first}\nIts command said this:\n{second}",
        scene.did
    );
}
