//! A new server that will not take one of somebody's spaces. The others can go
//! with `--leave-space`, which `move-in` says of the same trouble. `move-out`
//! names no way but to leave all of them behind.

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

use mover::*;
use review31_moving::Scene;
use solarpds_store::space::archive_head;

#[test]
fn whoever_has_one_space_that_is_refused_is_told_how_to_take_the_others_along() {
    let scene = Scene::going("one-refused");
    let (own, far) = (scene.own(), scene.far());
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    for uri in [&own, &far] {
        write(&scene.here(), &scene.did, uri, "one", "a line", &[]);
    }
    let refused = far.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.space.importRepo"
            && archive_head(&mut &req.body[..]).unwrap().space == refused)
            .then(|| Reply::error(400, "InvalidRequest", "a record is nested too deep"))
    });
    for _ in 0..2 {
        let ran = scene.leave(&[]);
        assert!(!ran.ok, "{}", ran.said);
        // This is the way, and it works.
        if !ran.said.contains("--leave-space") {
            let one = scene.leave(&["--leave-space", &far]);
            assert_eq!(notes(&scene.other.store(), &scene.did, &own), ["one"]);
            panic!(
                "the run that is refused says:\n{}\nwhere --leave-space, of which it says \
                 nothing, takes the rest along:\n{}",
                ran.said, one.said
            );
        }
    }
}
