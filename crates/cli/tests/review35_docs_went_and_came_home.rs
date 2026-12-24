//! Somebody goes to another server, writes there and comes home again, all of it after
//! a copy of the store was made. The copy is put back. The steps in `docs/power.md`, and
//! the line that `spaces renew` prints, have the move that "an account that has moved
//! away since the copy was made" left by run once more. That is true of this one too, and
//! done for it, it puts the posts from the copy in the place of those that were written
//! while it was away, which are nowhere but at the other server by then.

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

/// Has the one who moves post in public, in this store.
fn post(scene: &Scene, db: &str, text: &str) {
    let record = format!(
        r#"{{"$type":"app.bsky.feed.post","text":"{text}","createdAt":"2026-12-01T00:00:00.000Z"}}"#
    );
    std::fs::write(scene.dir.file("post.json"), record).unwrap();
    let line = format!(
        "solarpds write {db} {} create app.bsky.feed.post post.json",
        scene.did
    );
    pasted(&scene.dir, &line).done();
}

/// Whether a post with these words is in the public repo that the other server has.
fn has_there(scene: &Scene, text: &str) -> bool {
    let mut car = Vec::new();
    let there = scene.other.store();
    there.export_repo(&scene.did, &mut car).unwrap();
    car.windows(text.len()).any(|part| part == text.as_bytes())
}

/// All is done as it is printed, for each account that it is printed of.
#[test]
fn what_was_posted_while_away_is_not_lost_by_doing_what_is_said() {
    let scene = Scene::going("r35-docs-went");
    let run = |line: &str| pasted(&scene.dir, line).done();
    // Somebody else here has a space, so that there is something to renew.
    let hers = room(&scene.stays, "hers");
    found(&scene.here(), &scene.stays, &hers, &[], false);
    write(&scene.here(), &scene.stays, &hers, "one", "before", &[]);
    post(&scene, "here.db", "before the copy");
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");

    scene.leave(&[]).done();
    post(&scene, "other.db", "written while away");
    scene.copy().done();
    scene.finish().done();
    assert!(has_there(&scene, "written while away"));

    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    let said = run("solarpds spaces renew here.db --trust-clock");
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(scene.directory.endpoint(&scene.did), "https://here.test");

    // It has moved away since the copy was made, and is active here again as it was then.
    // Were it said that this is not for whoever has come home by now, nobody would do it.
    let of_all = said.contains("an account that has moved away since the copy was made")
        && !said.contains("come home");
    let mut done = String::new();
    if of_all {
        run(&format!("solarpds deactivate here.db {}", scene.did));
        done = scene.leave(&[]).said;
    }
    assert!(
        has_there(&scene, "written while away"),
        "the post was nowhere else, and is gone by doing what was printed:\n{said}\nThe move-out \
         said no more than this:\n{done}"
    );
}
