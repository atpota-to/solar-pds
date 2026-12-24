//! What was tried of the rule that a move counts as made if the directory names this server
//! and this store's key for the repo, and of who is taken for the one who is asking, and
//! held.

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
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, Service, State};
use solarpds_repo::{Curve, SigningKey};
use std::sync::{Arc, Mutex};

fn key(byte: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[byte; 32]).unwrap()
}

fn silent(scene: &Scene) {
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
}

/// The first run, and a second of which the directory takes the operation without an answer.
fn taken_unanswered(scene: &Scene) {
    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(match directory.log(&did).len() {
            1 => reply,
            _ => Reply::error(504, "UpstreamTimeout", "Gateway Timeout"),
        })
    });
    assert!(!scene.finish().ok);
    straight(scene);
}

/// The old server is asked to sign what was there before with this server, this store's
/// keys and the owner's in the place of its own, and nothing else is different, to the byte.
#[test]
fn the_old_server_is_asked_to_sign_no_more_than_the_move() {
    let scene = Scene::coming("r38-bytes");
    // Other names, services and keys than a move has to do with, in an order of their own.
    let mut state = scene.directory.state(&scene.did);
    let service = |kind: &str, endpoint: &str| Service {
        kind: kind.to_owned(),
        endpoint: endpoint.to_owned(),
    };
    let labels = service("AtprotoLabeler", "https://labels.test");
    state
        .services
        .insert(0, ("atproto_labeler".to_owned(), labels));
    state
        .services
        .push(("a".to_owned(), service("Other", "https://a.test")));
    state.also_known_as.push("at://second.test".to_owned());
    state = state.with_method("atproto_label", &key(0x21).public());
    let prev = plc::cid(scene.directory.log(&scene.did).last().unwrap()).unwrap();
    let theirs = scene.other.store().plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &theirs).unwrap();
    scene.directory.take(&scene.did, op);

    let asked: Arc<Mutex<Vec<u8>>> = Arc::default();
    let keeps = asked.clone();
    scene.other.twist(move |req| {
        if req.nsid == "com.atproto.identity.signPlcOperation" {
            *keeps.lock().unwrap() = req.body.clone();
        }
        None
    });
    let hers = key(0x61).public().to_did_key();
    scene.copy().done();
    let last = ["--recovery-key", hers.as_str(), "--token", "12345-ABCDE"];
    scene.run(scene.in_args(), &last).done();

    let here = scene.here();
    let account = here.account(&scene.did).unwrap().unwrap();
    let kem = here.kem_key(&account).unwrap().unwrap();
    let kem = SigningKey::from_bytes(Curve::P256, &kem).unwrap();
    let wanted: State = State {
        rotation_keys: vec![hers, here.plc_rotation_key().unwrap().public().to_did_key()],
        services: vec![
            state.services[0].clone(),
            state.services[2].clone(),
            (
                "atproto_pds".to_owned(),
                service("AtprotoPersonalDataServer", "https://here.test"),
            ),
        ],
        ..state
    }
    .with_method(
        "atproto",
        &here.signing_key_public(&account).unwrap().unwrap(),
    )
    .with_method("atproto_kem", &kem.public());
    let Value::Map(made) = wanted.operation(None) else {
        panic!("no map");
    };
    let mut fields: Vec<_> = made
        .iter()
        .filter(|(name, _)| name.0 != "type" && name.0 != "prev")
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    fields.push((
        solarpds_drisl::Key("token".to_owned()),
        Value::Text("12345-ABCDE".to_owned()),
    ));
    let mut bytes = Vec::new();
    let fields = solarpds_drisl::Map::from_entries(fields).unwrap();
    assert!(Value::Map(fields).encode(&mut bytes));
    let mut json = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut json).unwrap();
    assert_eq!(
        String::from_utf8(asked.lock().unwrap().clone()).unwrap(),
        String::from_utf8(json).unwrap()
    );
}

/// One of the accounts here is not known to the directory: a name alone is not enough then,
/// and with the DID that is named the move is finished. A name may be typed in capitals.
#[test]
fn whom_the_directory_does_not_know_is_in_nobodys_way() {
    let scene = Scene::coming("r38-unknown");
    taken_unanswered(&scene);
    silent(&scene);
    let last = ["--token", "x"];
    let mut args = scene.in_args();
    {
        let here = scene.here();
        for did in ["did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", "did:web:mover.test"] {
            here.create_account(did, &key(0x31), now()).unwrap();
            here.deactivate(did, now()).unwrap();
        }
    }
    args[5] = "MOVER.test";
    let named = format!("--handle {}", scene.did);
    scene.run(args.clone(), &last).stopped(&["502", &named]);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    // Nothing is done for one that cannot move, or that is not known.
    for did in ["did:web:mover.test", "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"] {
        args[5] = did;
        scene.run(args.clone(), &last).stopped(&["502"]);
        assert_eq!(active(&scene.here(), did), Some(false));
    }
    args[5] = &scene.did;
    scene.run(args, &last).stopped(&["has moved here"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
}

/// More are deactivated here than the directory is asked about.
#[test]
fn a_name_is_not_enough_where_not_all_were_looked_up() {
    let scene = Scene::coming("r38-crowd");
    taken_unanswered(&scene);
    silent(&scene);
    // Each has the operations of somebody who lives here.
    let state = scene.directory.state(&scene.stays);
    {
        let here = scene.here();
        for n in 0..100u32 {
            let state = State::new(
                vec![key(0x51).public().to_did_key()],
                &key(0x52).public(),
                &format!("n{n}.test"),
                state.pds().unwrap(),
            );
            let op = plc::sign(&state.operation(None), &key(0x51)).unwrap();
            let did = plc::did_for_genesis(&op).unwrap();
            scene.directory.take(&did, op);
            here.create_account(&did, &key(0x52), now()).unwrap();
            here.deactivate(&did, now()).unwrap();
        }
    }
    let said = scene.finish().stopped(&["502", "only the first 100"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(false), "{said}");
    let mut args = scene.in_args();
    args[5] = &scene.did;
    let said = scene
        .run(args, &["--token", "x"])
        .stopped(&["has moved here"]);
    assert_eq!(active(&scene.here(), &scene.did), Some(true), "{said}");
}

/// A copy from when she was away is put back. What she says to the first run of a space that
/// is to stay, and of all of them, is in the command that it prints, and is so.
#[test]
fn what_is_to_stay_there_is_in_the_command_and_stays() {
    for (name, all) in [("r38-one-stays", false), ("r38-all-stay", true)] {
        let scene = Scene::going(name);
        let run = |line: &str| pasted(&scene.dir, line).done();
        let (own, other) = (scene.own(), room(&scene.did, "other"));
        for uri in [&own, &other] {
            found(&scene.here(), &scene.did, uri, &[&scene.stays], false);
            write(&scene.here(), &scene.did, uri, "one", "before", &[]);
        }
        scene.leave(&[]).done();
        run(
            "solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db",
        );
        for uri in [&own, &other] {
            write(
                &scene.other.store(),
                &scene.did,
                uri,
                "two",
                "while away",
                &[],
            );
        }
        scene.copy().done();
        scene.finish().done();
        run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
        let more = if all {
            vec!["--without-spaces"]
        } else {
            vec!["--leave-space", own.as_str()]
        };
        let said = scene
            .run(scene.in_args(), &more)
            .stopped(&["This finishes the move"]);
        let line = printed(&said, "solarpds move-in");
        assert!(line.contains(&more.join(" ")), "{line}");
        let ran = pasted(&scene.dir, &line).done();
        let here = scene.here();
        assert_eq!(active(&here, &scene.did), Some(true));
        assert!(notes(&here, &scene.did, &own).len() < 2, "{ran}");
        let came = notes(&here, &scene.did, &other).len();
        assert_eq!(came == 2, !all, "{ran}");
    }
}
