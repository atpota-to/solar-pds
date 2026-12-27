//! Somebody was turned off here by the owner of this server, and runs the server that a
//! newcomer comes from. The newcomer's first run copies the newcomer and prints the second,
//! with the name in it. By then the old server says that the name is that of the one who was
//! turned off.
//!
//! The second run does nothing for that one, and prints a command that would. Whoever pastes
//! what is printed is to be told by then that this is somebody who lives here, or is to be
//! led to the newcomer, whom the first run has copied.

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
fn whoever_lives_here_is_said_to_before_a_command_is_printed_that_lets_them_in() {
    let scene = Scene::coming("r40-led");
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
    assert_eq!(active(&scene.here(), &scene.stays), Some(false));
    // A mend by words may be in others than these.
    if second.contains("lives here") || second.contains(&scene.did) {
        return;
    }
    let line = printed(&second, "solarpds move-in");
    let third = pasted(&scene.dir, &line).said;
    assert_eq!(
        active(&scene.here(), &scene.stays),
        Some(false),
        "{} was copied, and not {}, who was turned off here. The second run said this:\n{second}\n\
         $ {line}\n{third}",
        scene.did,
        scene.stays
    );
}
