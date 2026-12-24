//! `docs/identity.md` has two moves for what the other server has of a space that a
//! finished move left as it is here, and says what the first of them costs: what was
//! posted there in public. The preferences go the same way, and are not named: those from
//! here, which are from the day of the copy, take the place of what she set there since.
//!
//! She does just what it says. What she set while she was away is to be somewhere
//! afterwards, or somebody has to have said before that it will not.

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
use review32_leave::{pasted, printed, straight};
use solarpds_drisl::Value;
use solarpds_store::Store;

/// Where she reads what the two moves cost.
const DOCUMENT: &str = include_str!("../../../docs/identity.md");

/// Preferences that mute this word, as an app sends them.
fn muting(word: &str) -> String {
    let kind = "app.bsky.actor.defs#mutedWordsPref";
    let item = format!(r#"{{"value":"{word}","targets":["content"]}}"#);
    format!(r#"{{"preferences":[{{"$type":"{kind}","items":[{item}]}}]}}"#)
}

/// Keeps what an app sent as preferences in a store.
fn prefer(store: &Store, did: &str, sent: &[u8]) {
    let sent = solarpds_drisl::from_json(sent).unwrap();
    let mut bytes = Vec::new();
    assert!(sent.get("preferences").unwrap().encode(&mut bytes));
    let who = store.account(did).unwrap().unwrap();
    store.set_preferences(&who, &bytes).unwrap();
}

/// What a server with this store gives an app for the preferences.
fn preferences(store: &Store, did: &str) -> String {
    let who = store.account(did).unwrap().unwrap();
    let Some(bytes) = store.preferences(&who).unwrap() else {
        return r#"{"preferences":[]}"#.to_owned();
    };
    let mut json = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut json).unwrap();
    assert!(matches!(Value::decode(&bytes).unwrap(), Value::Array(_)));
    format!(r#"{{"preferences":{}}}"#, String::from_utf8(json).unwrap())
}

/// Has the other server keep preferences as a real one does: what it is sent takes the place
/// of what it has.
fn keeps_preferences(scene: &Scene) {
    let other = scene.other.clone();
    scene.other.twist(move |req| match req.nsid.as_str() {
        "app.bsky.actor.getPreferences" => {
            let has = preferences(&other.store(), &req.who);
            Some(Reply::of(200, "application/json", has.into_bytes()))
        }
        "app.bsky.actor.putPreferences" => {
            prefer(&other.store(), &req.who, &req.body);
            Some(Reply::nothing())
        }
        _ => None,
    });
}

#[test]
fn what_she_set_while_she_was_away_is_somewhere_after_the_two_moves() {
    let scene = Scene::going("r42-preferences");
    straight(&scene);
    keeps_preferences(&scene);
    let (own, did) = (scene.own(), scene.did.clone());
    prefer(&scene.here(), &did, muting("before").as_bytes());
    found(&scene.here(), &did, &own, &[&scene.stays], false);
    write(&scene.here(), &did, &own, "one", "before", &[]);
    scene.leave(&["--leave-space", &own]).done();
    let copies = "solarpds wind-down here.db && mkdir copy && cp here.db copy/ && \
                  solarpds wake here.db";
    pasted(&scene.dir, copies).done();

    // Away: another of the space, and another word that she does not want to read.
    let there = scene.other.store();
    found(&there, &did, &own, &[&scene.stays], false);
    write(&there, &did, &own, "two", "while away", &[]);
    prefer(&there, &did, muting("while-away").as_bytes());
    drop(there);

    // Home, and the copy is put back, as `docs/power.md` has it.
    let replace = ["--replace-space", own.as_str()];
    let mut said = String::new();
    let mut run = |ran: Ran| {
        said.push_str(&ran.said);
        ran.said
    };
    let first = run(scene.run(scene.in_args(), &replace));
    run(pasted(&scene.dir, &printed(&first, "solarpds move-in")));
    let back = "rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db";
    pasted(&scene.dir, back).done();
    let first = run(scene.run(scene.in_args(), &replace));
    run(pasted(&scene.dir, &printed(&first, "solarpds move-in")));
    assert_eq!(notes(&scene.here(), &did, &own), ["one"]);
    assert!(preferences(&scene.other.store(), &did).contains("while-away"));

    // And the two moves, for what the other server has of the space.
    run(scene.leave(&["--leave-space", &own]));
    let first = run(scene.run(scene.in_args(), &replace));
    run(pasted(&scene.dir, &printed(&first, "solarpds move-in")));
    assert_eq!(notes(&scene.here(), &did, &own), ["two"]);

    let words = |it: &str| it.split_whitespace().collect::<Vec<_>>().join(" ");
    let paragraph = DOCUMENT
        .split("\n\n")
        .map(words)
        .find(|it| it.contains("two whole moves"))
        .expect("the paragraph on the two moves");
    let told = paragraph.contains("preferences") || said.contains("preferences");
    let (here, there) = (
        preferences(&scene.here(), &did),
        preferences(&scene.other.store(), &did),
    );
    assert!(
        told || here.contains("while-away") || there.contains("while-away"),
        "what she set while she was away was at {} alone, and is nowhere now: here {here}, there \
         {there}. What she was told of it:\n{paragraph}\n\n{said}",
        scene.other.url
    );
}
