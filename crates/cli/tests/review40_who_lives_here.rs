//! A run of `move-in` that finishes a move goes by the DID document that is kept here: an
//! account lives here if that names this server, and is on its way if not. These are the
//! places that write that document, and what a run says of the account afterwards. Whoever
//! lives here is told that `--replace-space` is left out, and for one on the way it is in
//! the command that is printed.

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
use review32_leave::*;

/// Whether the first run says of this account, which is deactivated, that it lives here.
#[track_caller]
fn lives_here(scene: &Scene, did: &str) -> bool {
    let (own, who) = (room(did, "own"), did.to_owned());
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.server.createSession").then(|| {
            Reply::json(&serde_json::json!({
                "did": who, "accessJwt": who, "refreshJwt": "refresh",
            }))
        })
    });
    let mut args = scene.in_args();
    args[5] = did;
    let said = scene
        .run(args, &["--replace-space", &own])
        .stopped(&["This finishes the move"]);
    scene.other.straight();
    let line = printed(&said, "solarpds move-in");
    let left_out = said.contains("--replace-space is left out");
    assert_eq!(line.contains("--replace-space"), !left_out, "{said}");
    left_out
}

/// Has the directory take the operation of her second run, and give no answer to it.
fn unanswered(scene: &Scene) {
    let (directory, who) = (scene.directory.clone(), scene.did.clone());
    let before = directory.log(&who).len();
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(if directory.log(&who).len() == before {
            reply
        } else {
            Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
        })
    });
    scene.finish().stopped(&["may have taken"]);
    straight(scene);
}

#[test]
fn whoever_was_made_here_or_has_a_document_that_is_written_otherwise_lives_here() {
    let scene = Scene::coming("r40-made-here");
    let did = &scene.stays;
    pasted(&scene.dir, &format!("solarpds deactivate here.db {did}")).done();
    assert!(lives_here(&scene, did));

    let key = scene.directory.key(did, "atproto").unwrap();
    let kem = scene.directory.key(did, "atproto_kem").unwrap();
    let method = |name: &str, key: &str| {
        serde_json::json!({
            "id": format!("{did}#{name}"), "type": "Multikey", "controller": did,
            "publicKeyMultibase": key.trim_start_matches("did:key:"),
        })
    };
    let service = |id: &str, at: &str| {
        serde_json::json!({
            "id": id, "type": "Any", "serviceEndpoint": at,
        })
    };
    let document = |services: serde_json::Value| {
        let document = serde_json::json!({
            "@context": ["https://www.w3.org/ns/did/v1"],
            "id": did,
            "alsoKnownAs": ["at://stays.test"],
            "verificationMethod": [method("atproto", &key), method("atproto_kem", &kem)],
            "service": services,
        });
        std::fs::write(scene.dir.file("did.json"), document.to_string()).unwrap();
        pasted(&scene.dir, "solarpds identity here.db did.json").done();
    };
    // In capitals, with a slash, with the DID before the name, and after another service.
    document(serde_json::json!([
        service("#labels", "https://labels.test"),
        service(&format!("{did}#atproto_pds"), "https://HERE.test/"),
    ]));
    assert!(lives_here(&scene, did));
    // This server under the name of another service is not where the account is.
    document(serde_json::json!([
        service("#labels", "https://here.test"),
        service("#atproto_pds", "https://other.test"),
    ]));
    assert!(!lives_here(&scene, did));
    document(serde_json::json!([]));
    assert!(!lives_here(&scene, did));
}

#[test]
fn a_newcomer_is_on_the_way_until_the_move_is_made() {
    let scene = Scene::coming("r40-newcomer");
    straight(&scene);
    scene.copy().done();
    unanswered(&scene);
    assert!(!lives_here(&scene, &scene.did));
    scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    let line = format!("solarpds deactivate here.db {}", scene.did);
    pasted(&scene.dir, &line).done();
    assert!(lives_here(&scene, &scene.did));
}

#[test]
fn and_so_is_whoever_comes_home_and_whoever_is_put_back_to_a_copy_from_before() {
    let scene = Scene::going("r40-home");
    straight(&scene);
    let run = |line: &str| pasted(&scene.dir, line).done();
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    scene.copy().done();
    unanswered(&scene);
    assert!(!lives_here(&scene, &scene.did));
    scene.finish().done();
    run(&format!("solarpds deactivate here.db {}", scene.did));
    assert!(lives_here(&scene, &scene.did));
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    assert!(!lives_here(&scene, &scene.did));
    // Finished without the old server, which does not answer.
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    scene
        .run(scene.did_args(), &["--token", "x"])
        .stopped(&["has moved here", "one thing is left"]);
    run(&format!("solarpds deactivate here.db {}", scene.did));
    assert!(lives_here(&scene, &scene.did));
}
