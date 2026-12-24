//! Somebody was away when a copy of the store was made, and has come home since. The
//! copy is put back. `docs/power.md` says that "the first run of the `move-in` that it
//! came by prints the command that finishes its move once more". That run begins by
//! signing in at the other server. Where that no longer has the account, or is no more,
//! it ends there and prints no command: the account is active nowhere, `activate` is
//! refused, and nothing that is printed or in those steps says what does help. That is
//! the second run with any word for the code, of which only `docs/identity.md` speaks.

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
use review32_leave::pasted;

/// Somebody who left, was away when the copy was made and came home, and a store that
/// was put back to that copy, with all done that comes before her in the steps.
fn put_back(name: &str) -> Scene {
    let scene = Scene::going(name);
    let run = |line: &str| pasted(&scene.dir, line).done();
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    scene.copy().done();
    scene.finish().done();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert_eq!(scene.directory.endpoint(&scene.did), "https://here.test");
    scene
}

/// The other server says `reply` from now on, whatever it is asked. The first run
/// of `move-in` is to name a way on.
#[track_caller]
fn told_a_way_on(scene: &Scene, reply: Reply) {
    scene.other.twist(move |_| Some(reply.clone()));
    let first = scene.copy_by_did();
    assert!(!first.ok, "{}", first.said);
    // What somebody would try by themselves does not do.
    let line = format!("solarpds activate here.db {}", scene.did);
    let activate = pasted(&scene.dir, &line).stopped(&["does not name the key"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    // This does, and she cannot know.
    let last = scene.run(scene.did_args(), &["--token", "x"]);
    if active(&scene.here(), &scene.did) != Some(true) {
        pasted(&scene.dir, &line).done();
    }
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert!(
        first.said.contains("--token"),
        "she is active nowhere, and the first run says no more than this:\n{}\n`activate` \
         says:\n{activate}\nWith `--token x`, of which neither says anything, she is active \
         again:\n{}",
        first.said,
        last.said
    );
}

/// She deleted the account that was left there, or whoever runs that server did.
#[test]
fn whoever_deleted_the_account_at_the_other_server_is_told_a_way_on() {
    let scene = put_back("r35-docs-deleted");
    let unknown = Reply::error(
        401,
        "AuthenticationRequired",
        "Invalid identifier or password",
    );
    told_a_way_on(&scene, unknown);
}

/// The other server is no more, and what stands in its place answers for nobody.
#[test]
fn whoever_came_from_a_server_that_is_gone_is_told_a_way_on() {
    let scene = put_back("r35-docs-gone");
    told_a_way_on(&scene, Reply::error(502, "BadGateway", "Bad gateway"));
}
