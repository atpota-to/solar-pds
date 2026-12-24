//! Somebody went to another server without her spaces, made hers there anew, and came home
//! with `--replace-space`, as the first run had asked her to choose. She has lived here since:
//! she took somebody out of the space and wrote in it. Then she was deactivated here by hand,
//! and to be active again she runs the `move-in` that she came by once more.
//!
//! What she wrote since is here and nowhere else. `docs/identity.md` says of the command that
//! is printed then that it "does no harm" where the account only was deactivated here: "what is
//! known to be later here stays, with `--replace-space` as well".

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
use solarpds_syntax::Did;

#[test]
fn what_she_wrote_since_she_came_home_is_not_replaced_by_what_was_there_before() {
    let scene = Scene::going("r39-replace-again");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&["--without-spaces"]).done();
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[&scene.stays, FAR], false);
    write(&there, &scene.did, &own, "two", "while away", &[]);
    drop(there);
    scene.copy().stopped(&["--replace-space"]);
    let chosen = ["--replace-space", own.as_str()];
    let line = printed(
        &scene.run(scene.in_args(), &chosen).done(),
        "solarpds move-in",
    );
    pasted(&scene.dir, &line).done();
    let so = whereabouts(&scene);
    assert!(so.here && !so.there, "{so:?}");

    // She lives here.
    let here = scene.here();
    let hosted = here.hosted_space(space(&own)).unwrap().unwrap();
    let far = Did::new(FAR).unwrap();
    here.space_members_remove(&hosted, &[far], now()).unwrap();
    write(&here, &scene.did, &own, "three", "home again", &[]);
    let before = (members(&here, &own), notes(&here, &scene.did, &own));
    pasted(
        &scene.dir,
        &format!("solarpds deactivate here.db {}", scene.did),
    )
    .done();

    let first = scene.run(scene.in_args(), &chosen).stopped(&[&scene.did]);
    let command = ["solarpds move-in", "solarpds activate"]
        .into_iter()
        .find(|command| first.contains(command))
        .unwrap();
    let last = pasted(&scene.dir, &printed(&first, command)).said;
    assert_eq!(active(&here, &scene.did), Some(true), "{last}");
    let after = (members(&here, &own), notes(&here, &scene.did, &own));
    assert_eq!(
        before, after,
        "the members and the notes of {own}, before and after. The first run said this:\n{first}\n\
         and the command that it printed this:\n{last}"
    );
}
