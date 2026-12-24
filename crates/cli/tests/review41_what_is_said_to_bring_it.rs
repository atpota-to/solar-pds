//! Somebody made her space anew at the server that she was away at, wrote in it, and came
//! home with `--replace-space`. A run that finishes a move leaves that flag out by now, and
//! says what brings the other server's copy all the same: `move-out` to there with
//! `--leave-space`, and then `move-in` with `--replace-space`.
//!
//! She does just that. What has nothing to do with that space is to be somewhere still
//! afterwards, or a run before the first of the two moves has to have said that it will not.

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
use review32_leave::{directory_does, pasted, printed, straight};

/// Writes a public post into a store, as an app does at that server.
fn post(scene: &Scene, db: &str, key: &str) {
    let text =
        r#"{"$type":"app.bsky.feed.post","text":"a","createdAt":"2026-12-24T01:00:00.000Z"}"#;
    std::fs::write(scene.dir.file("post.json"), text).unwrap();
    let line = format!(
        "solarpds write {db} {} create app.bsky.feed.post {key} post.json",
        scene.did
    );
    pasted(&scene.dir, &line).done();
}

/// Whether a public post is in a store.
fn has(scene: &Scene, db: &str, key: &str) -> bool {
    let words = ["record", db, &scene.did, "app.bsky.feed.post", key];
    let ran = solarpds(&scene.dir, &words).output().unwrap();
    ran.status.success()
}

/// She has been away with a copy of the store made meanwhile, and is about to come home.
/// Gives the first run of her way, and all that she has chosen for her space.
fn away(name: &str) -> (Scene, String, String) {
    let scene = Scene::going(name);
    straight(&scene);
    let (own, did) = (scene.own(), scene.did.clone());
    found(&scene.here(), &did, &own, &[&scene.stays], false);
    write(&scene.here(), &did, &own, "one", "before", &[]);
    scene.leave(&["--without-spaces"]).done();
    let copies = "solarpds wind-down here.db && mkdir copy && cp here.db copy/ && \
                  solarpds wake here.db";
    pasted(&scene.dir, copies).done();
    let there = scene.other.store();
    found(&there, &did, &own, &[&scene.stays], false);
    write(&there, &did, &own, "two", "while away", &[]);
    let first = format!(
        "solarpds move-in here.db --from {} --handle {did} --password <password> --hostname \
         here.test --plc {} --replace-space {own}",
        scene.other.url, scene.directory.url
    );
    (scene, own, first)
}

/// The copy is put back, as `docs/power.md` says.
fn put_back(scene: &Scene) {
    let line = "rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db";
    pasted(&scene.dir, line).done();
}

/// Runs this and what is printed from then on, until she is active here. Gives all that
/// was said.
#[track_caller]
fn goes_on(scene: &Scene, line: &str) -> String {
    let (mut line, mut all) = (line.to_owned(), String::new());
    for _ in 0..5 {
        let said = pasted(&scene.dir, &line).said;
        all.push_str(&format!("$ {line}\n{said}\n"));
        if active(&scene.here(), &scene.did) == Some(true) {
            return all;
        }
        let activate = said.contains("`solarpds activate");
        line = printed(
            &said,
            ["solarpds move-in", "solarpds activate"][usize::from(activate)],
        );
    }
    panic!("there is no end to it:\n{all}");
}

/// The two moves that are said to bring what the other server has of the space, if this says
/// so.
#[track_caller]
fn makes_the_two_moves(scene: &Scene, own: &str, first: &str, said: &str) -> String {
    if !said.contains("`move-out` to that server with --leave-space") {
        return "(nothing leads her there)".to_owned();
    }
    let out = scene.leave(&["--leave-space", own]).done();
    let copied = pasted(&scene.dir, first).done();
    let last = pasted(&scene.dir, &printed(&copied, "solarpds move-in")).done();
    format!("$ move-out --leave-space\n{out}\n$ {first}\n{copied}\n$ and the second\n{last}")
}

/// `docs/power.md` knows it: her posts since the copy are at the other server alone, `until
/// the account moves there once more: that puts the posts from here in the place of those`.
#[test]
fn what_she_posted_while_she_was_away_is_somewhere_after_it() {
    let (scene, own, first) = away("r41-posts");
    post(&scene, "other.db", "away");
    let copied = pasted(&scene.dir, &first).done();
    pasted(&scene.dir, &printed(&copied, "solarpds move-in")).done();
    assert!(has(&scene, "here.db", "away"));
    put_back(&scene);
    let said = goes_on(&scene, &first);
    assert!(!has(&scene, "here.db", "away") && has(&scene, "other.db", "away"));
    let told = said.contains("public") || said.contains("posted");
    let did = makes_the_two_moves(&scene, &own, &first, &said);
    assert!(
        told || has(&scene, "here.db", "away") || has(&scene, "other.db", "away"),
        "what she had posted while she was away was at {} alone, and is nowhere now:\n{said}\n{did}",
        scene.other.url
    );
}

/// After she had come home she deleted her account there, or the server did. It does not let
/// her in, and the first run says of what it has of the space that it `stays there`, and what
/// brings it. `move-out` makes an account there anew, which has nothing of the space.
#[test]
fn the_space_itself_is_somewhere_after_it_where_she_has_no_account_there_any_more() {
    let (scene, own, first) = away("r41-gone");
    let copied = pasted(&scene.dir, &first).done();
    pasted(&scene.dir, &printed(&copied, "solarpds move-in")).done();
    put_back(&scene);
    pasted(&scene.dir, "rm -rf other.db other.db-* other.db.blobs").done();
    let said = goes_on(&scene, &first);
    says(&said, "Invalid identifier or password");
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
    let did = makes_the_two_moves(&scene, &own, &first, &said);
    assert_eq!(
        notes(&scene.here(), &scene.did, &own),
        ["one"],
        "nothing is left of the space at either server:\n{said}\n{did}"
    );
}

/// Nothing was put back. Her first run had brought the space, the second got no answer from
/// the directory, and she begins again with the first command.
#[test]
fn what_she_wrote_since_is_somewhere_after_it_where_the_space_had_come_already() {
    let (scene, own, first) = away("r41-came");
    let copied = pasted(&scene.dir, &first).done();
    let (plc, who) = (scene.directory.clone(), scene.did.clone());
    let before = plc.log(&who).len();
    scene.directory.twist(move |req| {
        let reply = directory_does(&plc, req);
        Some(if plc.log(&who).len() == before {
            reply
        } else {
            Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
        })
    });
    pasted(&scene.dir, &printed(&copied, "solarpds move-in")).stopped(&["may have taken"]);
    straight(&scene);
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["two"]);
    let said = goes_on(&scene, &first);
    let untrue = said.contains(&format!("What the other server has of {own} stays there"));
    write(&scene.here(), &scene.did, &own, "three", "since", &[]);
    let did = makes_the_two_moves(&scene, &own, &first, &said);
    let has = notes(&scene.here(), &scene.did, &own);
    assert!(
        !untrue || has.contains(&"three".to_owned()),
        "all that the other server had was here, and she was told that it stays there, and to \
         fetch it. She has {has:?} now:\n{said}\n{did}"
    );
}
