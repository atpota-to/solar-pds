//! What held of what `move-in` does and says where the PLC directory names this server
//! already: for somebody whose name another account here has as well, and for somebody who
//! lives here, was deactivated by hand and runs the command that finishes a move.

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
use review32_leave::{pasted, printed, whereabouts};
use solarpds_repo::plc;

/// She has moved in and is active here, and one thing was left: the old server went to sleep
/// before it had deactivated her. "Run this same command again." Somebody who is deactivated
/// here has the directory say that they go by her name. That server sleeps on.
#[test]
fn nobody_is_let_back_in_by_the_last_step_of_one_who_is_active_here() {
    let scene = Scene::coming("r38-last-step");
    scene.copy().done();
    scene.other.twist(|req| {
        let last = req.nsid == "com.atproto.server.deactivateAccount";
        last.then(|| Reply::error(502, "BadGateway", "Bad gateway"))
    });
    scene.finish().stopped(&["One thing is left"]);
    let line = format!("solarpds deactivate here.db {}", scene.stays);
    pasted(&scene.dir, &line).done();
    let mut state = scene.directory.state(&scene.stays);
    state.also_known_as = vec!["at://mover.test".to_owned()];
    let prev = plc::cid(scene.directory.log(&scene.stays).last().unwrap()).unwrap();
    let ours = scene.here().plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    scene.directory.take(&scene.stays, op);

    let bad = || Reply::error(502, "BadGateway", "Bad gateway");
    scene.other.twist(move |_| Some(bad()));
    let said = scene.finish().stopped(&[]);
    let here = scene.here();
    let name = |did: &str| here.account(did).unwrap().unwrap().handle;
    assert_eq!(active(&here, &scene.stays), Some(false), "{said}");
    assert_eq!(name(&scene.stays).as_deref(), Some("stays.test"), "{said}");
    assert_eq!(name(&scene.did).as_deref(), Some("mover.test"), "{said}");
    // Once it answers, that is still all there is to do.
    scene.other.straight();
    scene.finish().done();
    let so = whereabouts(&scene);
    assert!(so.here && !so.there, "{so:?}");
}

/// She lives here. Since she came she has taken somebody out of one space, and has deleted
/// another. The server that she came from still has both as they were. The command that
/// finishes a move, which is printed as one of two, brings none of that back.
#[test]
fn finishing_a_move_that_is_long_made_lets_nobody_back_into_a_space() {
    let scene = Scene::coming("r38-long-made");
    let (kept, gone) = (room(&scene.did, "kept"), room(&scene.did, "gone"));
    let there = scene.other.store();
    for uri in [&kept, &gone] {
        found(&there, &scene.did, uri, &[&scene.stays, FAR], true);
        write(&there, &scene.did, uri, "one", "x", &[b"a picture"]);
    }
    drop(there);
    scene.copy().done();
    scene.finish().done();
    let here = scene.here();
    let hosted = here.hosted_space(space(&kept)).unwrap().unwrap();
    let far = solarpds_syntax::Did::new(FAR).unwrap();
    here.space_members_remove(&hosted, &[far], now()).unwrap();
    let hosted = here.hosted_space(space(&gone)).unwrap().unwrap();
    here.space_delete(&hosted, now()).unwrap();
    let before = [&kept, &gone].map(|uri| (members(&here, uri), notes(&here, &scene.did, uri)));
    let line = format!("solarpds deactivate here.db {}", scene.did);
    pasted(&scene.dir, &line).done();

    let said = scene.copy().stopped(&["solarpds activate"]);
    let last = pasted(&scene.dir, &printed(&said, "solarpds move-in")).done();
    assert!(whereabouts(&scene).here);
    let after = [&kept, &gone].map(|uri| (members(&here, uri), notes(&here, &scene.did, uri)));
    assert_eq!(before, after, "{last}");
}
