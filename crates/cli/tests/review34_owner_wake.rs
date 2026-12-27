//! Writes are closed here between the directory's yes and the account being active: the
//! one state in which an account is active nowhere that its identity leads to. What is
//! printed then is run as it stands.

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
use solarpds_store::{PowerState, Store};

/// The last words of the run name a command that opens writes, and say to run the
/// move once more after that. The command lacks the store.
#[test]
fn the_command_that_opens_writes_can_be_run_as_a_stopped_move_prints_it() {
    let scene = Scene::coming("r34-owner-wake");
    write(
        &scene.other.store(),
        &scene.did,
        &scene.far(),
        "one",
        "x",
        &[],
    );
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    let (moves, here) = (directory.log(&did).len(), scene.dir.file("here.db"));
    scene.other.twist(move |_| {
        if directory.log(&did).len() > moves {
            let store = Store::open_existing(&here).unwrap();
            store.set_power(PowerState::Asleep, None, now()).unwrap();
        }
        None
    });
    let said = scene
        .finish()
        .stopped(&["it is active there still", "run this same command again"]);
    scene.other.straight();
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
    let line = printed(&said, "solarpds wake");
    let woken = pasted(&scene.dir, &line);
    assert!(
        woken.ok,
        "`{line}` was printed, and says when it is run: {}",
        woken.said
    );
    scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(false));
}
