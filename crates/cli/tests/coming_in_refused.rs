//! What is refused of an account that comes in over the network: what a tool brings that is
//! not whole, and what a thief tries who has the pass, or a key from before, or the old server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod coming;
#[path = "../../store/tests/common/mod.rs"]
mod common;
mod mover;

use coming::{
    ACTIVATE, CAR, CREATE, HANDLE, IMPORT, MISSING, POST, PUT_PREFERENCES, SESSION, SIGN_IN,
    STATUS, Scene, UPLOAD, WANTED, access, blob_ref, did_key, key, record,
};
use common::Repo;
use mover::{now, says};
use serde_json::{Value as Json, json};
use solarpds_drisl::Cid;
use solarpds_store::RecordWrite;
use solarpds_syntax::Tid;
use std::collections::BTreeMap;

/// A repo of the account that somebody has made up, signed with this key.
fn made_up(scene: &Scene, by: &solarpds_repo::SigningKey, text: &str) -> Vec<u8> {
    let bytes = record(POST, json!({ "text": text }));
    let records = BTreeMap::from([(format!("{POST}/one"), (Cid::of_drisl(&bytes), bytes))]);
    let rev = Tid::from_parts(now(), 0).unwrap();
    let mut repo = Repo::from_records(&scene.did, records, rev);
    let commit = solarpds_repo::Commit::sign(&scene.did, rev, repo.commit.data, None, by);
    repo.commit_bytes.clear();
    commit.encode(&mut repo.commit_bytes);
    repo.commit_cid = Cid::of_drisl(&repo.commit_bytes);
    repo.car()
}

// ── Who may have the account made ──

/// Whoever has not the pass is told the same, whatever else they send and whether or not there
/// is a door, and leaves nothing behind.
#[test]
fn without_the_pass_there_is_one_answer() {
    let scene = Scene::new("no-pass");
    let server = scene.serve();
    let other = scene.account("old.db", "bob.example.org", "old.test", &[]);
    let no = |body: &Json, token: &str| {
        let answer = server.post(CREATE, token, body);
        answer
            .refused(400, "InvalidPassword", "the pass that `solarpds let-in`")
            .body
    };
    // Without a door the method is not there at all.
    let shut = server.post(CREATE, &scene.token(), &scene.wish("a-guess"));
    assert_eq!(shut.status, 501, "{}", shut.text());
    let pass = scene.pass(&[]);
    let said = no(&scene.wish("a-guess"), &scene.token());
    for body in [
        json!({"did": other, "handle": "bob.example.org", "password": pass}),
        json!({"did": other, "password": "a-guess"}),
        json!({"handle": HANDLE, "password": pass}),
        json!({"did": scene.did}),
        json!({"did": 7, "password": pass}),
        json!({}),
    ] {
        for token in ["", "a.b.c", &scene.token()] {
            assert_eq!(no(&body, token), said, "{body}");
        }
    }
    assert_eq!(scene.is_active(), None);
    // And nobody signs in to what is not there.
    let body = json!({"identifier": scene.did, "password": pass});
    let session = server.post(SIGN_IN, "", &body);
    assert_ne!(session.status, 200, "{}", session.text());
}

/// Whoever has the pass alone cannot have the account made: the server that the DID names has
/// to have signed that it is to come here, for this, and a moment ago.
#[test]
fn the_pass_alone_does_not_make_the_account() {
    let scene = Scene::new("pass-alone");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let wish = scene.wish(&pass);
    let with = |token: &str| server.post(CREATE, token, &wish);
    let time = now() / 1_000_000;

    assert_eq!(with("").status, 401);
    assert_eq!(with(&pass).status, 401);
    // Another account at the same old server, whose owner has the pass.
    let other = scene.account("old.db", "bob.example.org", "old.test", &[]);
    let theirs = |change: Json| scene.token_that(change);
    for (token, error) in [
        (theirs(json!({"iss": other})), "BadJwtIss"),
        (
            theirs(json!({"iss": format!("{}#atproto", scene.did)})),
            "BadJwtIss",
        ),
        (
            theirs(json!({"aud": "did:web:other.test"})),
            "BadJwtAudience",
        ),
        (theirs(json!({"aud": scene.did})), "BadJwtAudience"),
        (theirs(json!({"exp": time - 600})), "JwtExpired"),
        (theirs(json!({"exp": time + 86_400})), "BadJwt"),
        (
            theirs(json!({"lxm": "com.atproto.repo.uploadBlob"})),
            "BadJwtLexiconMethod",
        ),
        (theirs(json!({"lxm": null})), "BadJwtLexiconMethod"),
    ] {
        let answer = with(&token);
        assert_eq!(answer.status, 401, "{error}: {}", answer.text());
        assert_eq!(answer.json()["error"], json!(error), "{}", answer.text());
    }
    // The words of the one account signed with the key of the other.
    let old = scene.old();
    let bob = old.account(&other).unwrap().unwrap();
    let claims = json!({
        "iat": time, "iss": scene.did, "aud": "did:web:new.test", "exp": time + 60,
        "lxm": CREATE,
    });
    let claims = claims.to_string();
    let forged = old.sign_service_token(&bob, claims.as_bytes());
    let forged = with(&forged.unwrap().unwrap());
    forged.refused(401, "BadJwtSignature", "not signed with the key");
    assert_eq!(scene.is_active(), None);
    // Neither the directory nor what it said a moment ago is there: nobody can say whose key
    // it is, and nothing is made.
    drop(server);
    let server = scene.serve();
    scene
        .directory
        .twist(|_| Some(mover::Reply::error(500, "Down", "down")));
    let answer = scene.create(&server, &pass);
    assert!(answer.status >= 500, "{}", answer.text());
    assert_eq!(scene.is_active(), None);
}

/// A key that the DID had before signs nothing any more: not that the account is to come, and
/// a repo only as one that was there before.
#[test]
fn a_key_from_before_brings_no_account() {
    let scene = Scene::new("old-key");
    // The account has got a new key. Whoever has a copy of the store from before has the one
    // that it had.
    let signing = did_key(9);
    let state = json!({
        "verificationMethods": {"atproto": signing},
    });
    let op = scene.signed_by(&key(1), &state);
    scene.directory.take(&scene.did, coming::as_value(&op));

    let pass = scene.pass(&[]);
    let server = scene.serve();
    let answer = scene.create(&server, &pass);
    answer.refused(401, "BadJwtSignature", "not signed with the key");
    assert_eq!(scene.is_active(), None);
}

/// The account comes with the handle that its owner has said at the machine.
#[test]
fn a_tool_cannot_choose_another_handle_than_the_door_has() {
    let scene = Scene::new("handle");
    let pass = scene.pass(&["--handle", "ann.new.test"]);
    let server = scene.serve();
    let answer = scene.create(&server, &pass);
    answer.refused(400, "InvalidRequest", "comes with the handle ann.new.test");
    assert_eq!(scene.is_active(), None);
    let mut wish = scene.wish(&pass);
    wish["handle"] = json!("ANN.new.test");
    let made = server.post(CREATE, &scene.token(), &wish).done();
    assert_eq!(made.json()["did"], json!(scene.did));
    let wanted = server.get(WANTED, &access(&made)).done().json();
    assert_eq!(
        wanted["alsoKnownAs"][0],
        json!("at://ann.new.test"),
        "{wanted}"
    );
}

// ── The repo ──

/// What is no repo of the account's as its DID has it signed is not taken, and what is here
/// stays.
#[test]
fn a_repo_that_the_account_has_not_signed_is_refused() {
    let scene = Scene::new("repo");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    let bring = |car: &[u8]| server.ask(("POST", IMPORT), Some(&session), Some((CAR, car)));
    let empty = scene.at(&scene.new_store()).commit;

    let whole = scene.repo();
    let forged = made_up(&scene, &key(66), "a lie");
    // The rotation key is no key for a repo, and neither is the one that the account has here.
    let rotation = scene.old().plc_rotation_key().unwrap();
    let as_rotation = made_up(&scene, &rotation, "a lie");
    let other = scene.account("old.db", "bob.example.org", "old.test", &[]);
    let old = scene.old();
    let bobs = coming::car(&old, &old.account(&other).unwrap().unwrap());
    let mut flipped = whole.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 1;
    for (what, car, words) in [
        ("another's key", &forged[..], "signature"),
        ("a rotation key", &as_rotation, "signature"),
        ("another account's", &bobs, &*other),
        ("one bit", &flipped, "was not taken in"),
        ("cut short", &whole[..whole.len() - 9], "was not taken in"),
        ("nothing", b"", ""),
        ("no repo", b"hello", ""),
    ] {
        let answer = bring(car);
        assert_eq!(answer.status, 400, "{what}: {}", answer.text());
        says(&answer.text(), words);
        assert_eq!(scene.at(&scene.new_store()).commit, empty, "{what}");
    }
    // Nothing goes on without one, and what is sent before is not lost.
    let op = scene.signed(&server.get(WANTED, &session).json());
    let sent = scene.submit(&server, &session, &op);
    sent.refused(400, "InvalidRequest", "Bring the repo first");
    let activate = server.post_nothing(ACTIVATE, &session);
    activate.refused(400, "InvalidRequest", "Bring the repo first");
    bring(&whole).done();
    // A part of one, as a second run of a tool sends it, says what to do.
    scene.write("three", &json!({"text": "three"}));
    let old = scene.old();
    let account = scene.at(&old);
    let since = scene.at(&scene.new_store()).rev;
    let mut part = Vec::new();
    let mut export = old.export_start(&account, Some(since));
    while old.export_next(&mut export, &mut part, 1 << 20).unwrap() {}
    bring(&part).refused(400, "InvalidRequest", "Send the whole repo");
    scene.import(&server, &session).done();
    // What it had an hour ago would take back what it has written since.
    let older = bring(&whole);
    older.refused(400, "InvalidRequest", "--replace-posts");
    // Its revision may not be of tomorrow: nothing could be written after it.
    let status = server.get(STATUS, &session).done().json();
    assert_eq!(status["activated"], json!(false));
}

/// The account was here before, and something was written that the old server has not.
#[test]
fn what_is_only_here_is_not_lost_unless_its_owner_says_so() {
    let scene = Scene::new("only-here");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    scene.goes_in(&server, &pass);
    scene.is_here(&server);
    // It has written here, and it goes back to the old server by what its owner does there.
    let mine = record(POST, json!({"text": "only here"}));
    let write = RecordWrite::Create {
        collection: POST,
        rkey: "mine",
        record: &mine,
    };
    let store = scene.new_store();
    store.write(&scene.did, &[write], now()).unwrap();
    let old = scene.old();
    let there = scene.at(&old);
    let signing = old
        .signing_key_public(&there)
        .unwrap()
        .unwrap()
        .to_did_key();
    let server_key = old.plc_rotation_key().unwrap();
    let back = json!({
        "rotationKeys": [did_key(1), server_key.public().to_did_key()],
        "verificationMethods": {"atproto": signing},
        "services": {"atproto_pds": {
            "type": "AtprotoPersonalDataServer", "endpoint": "https://old.test",
        }},
    });
    let here = scene.new_store().plc_rotation_key().unwrap();
    scene
        .directory
        .take(&scene.did, coming::as_value(&scene.signed_by(&here, &back)));
    store.deactivate(&scene.did, now()).unwrap();
    drop(store);

    // Now it comes here again.
    scene
        .run(&["let-in", "new.db", &scene.did, "--close"], &[])
        .done();
    let pass = scene.pass(&["--recovery-key", &did_key(1)]);
    let session = access(&scene.create(&server, &pass).done());
    let import = scene.import(&server, &session);
    let said = import
        .refused(400, "InvalidRequest", "--replace-posts")
        .text();
    says(&said, &format!("{POST}/mine"));
    let store = scene.new_store();
    assert_eq!(store.counts_of(&scene.at(&store)).unwrap().1, 3);
    // The owner says so at the machine, while the tool waits.
    scene.let_in(&["--replace-posts"]);
    scene.import(&server, &session).done();
    scene.bring_blobs(&server, &session);
    let op = scene.signed(&server.get(WANTED, &session).done().json());
    scene.submit(&server, &session, &op).done();
    scene.is_here(&server);
}

// ── The blobs ──

/// An account does not go without what its records show, unless its owner lets it.
#[test]
fn a_blob_that_has_not_come_holds_the_account_back() {
    let scene = Scene::new("missing");
    let old = scene.old();
    let mut bytes = &b"nobody has it any more"[..];
    let lost = blob_ref(bytes, "image/png");
    old.upload_blob(&scene.at(&old), &mut bytes, "image/png", now())
        .unwrap();
    scene.write("three", &json!({"text": "three", "picture": lost}));
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    scene.import(&server, &session).done();
    let picture = Some(("*/*", &scene.picture[..]));
    server.ask(("POST", UPLOAD), Some(&session), picture).done();
    let page = server.get(MISSING, &session).done().json();
    assert_eq!(page["blobs"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(page["blobs"][0]["cid"], lost["ref"]["$link"]);
    assert_eq!(
        page["blobs"][0]["recordUri"],
        json!(format!("at://{}/{POST}/three", scene.did))
    );
    let status = server.get(STATUS, &session).done().json();
    assert_eq!(
        (&status["expectedBlobs"], &status["importedBlobs"]),
        (&json!(2), &json!(1))
    );
    let op = scene.signed(&server.get(WANTED, &session).done().json());
    let sent = scene.submit(&server, &session, &op);
    sent.refused(400, "InvalidRequest", "--leave-missing-blobs");
    assert_eq!(scene.directory.log(&scene.did).len(), 1);
    scene.let_in(&["--leave-missing-blobs"]);
    scene.submit(&server, &session, &op).done();
    assert_eq!(scene.is_active(), Some(true));
    // It can still be brought, and nothing else can.
    server.ask(("POST", UPLOAD), Some(&session), picture).done();
    let late = Some(("*/*", &b"nobody has it any more"[..]));
    server.ask(("POST", UPLOAD), Some(&session), late).done();
    let other = Some(("*/*", &b"something else"[..]));
    let other = server.ask(("POST", UPLOAD), Some(&session), other);
    assert_eq!(other.status, 403, "{}", other.text());
}

/// What comes counts against the door, and not against what somebody may leave unused.
#[test]
fn a_door_takes_as_much_as_its_owner_said() {
    let scene = Scene::new("most");
    let pass = scene.pass(&["--most", "1"]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    scene.import(&server, &session).done();
    let half = vec![1u8; 30_000_000];
    let up = |bytes: &[u8]| server.ask(("POST", UPLOAD), Some(&session), Some(("*/*", bytes)));
    up(&half).done();
    let door = scene.new_store().door(&scene.did, now()).unwrap().unwrap();
    assert!(door.taken >= 30_000_000, "{door:?}");
    // The same again is here whole already.
    up(&half).done();
    let again = scene.new_store().door(&scene.did, now()).unwrap().unwrap();
    assert_eq!(again.taken, door.taken);
}

// ── The operation ──

/// The old server is somebody else's, or a thief's: it signs what it likes. Nothing goes to
/// the directory from here that would not have the account be here, and its owner's alone.
#[test]
fn an_operation_that_says_something_else_is_not_sent() {
    let scene = Scene::new("operation");
    let pass = scene.pass(&["--recovery-key", &did_key(1)]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    scene.import(&server, &session).done();
    scene.bring_blobs(&server, &session);
    let wanted = server.get(WANTED, &session).done().json();
    let keys = wanted["rotationKeys"].as_array().unwrap().clone();
    assert_eq!(keys[0], json!(did_key(1)));
    let theirs = scene
        .old()
        .plc_rotation_key()
        .unwrap()
        .public()
        .to_did_key();
    let with = |name: &str, value: Json| {
        let mut wanted = wanted.clone();
        wanted[name] = value;
        scene.signed(&wanted)
    };
    let service =
        |kind: &str, endpoint: &str| json!({"atproto_pds": {"type": kind, "endpoint": endpoint}});
    let is_pds = "AtprotoPersonalDataServer";
    let mut methods = wanted["verificationMethods"].clone();
    methods["atproto"] = json!(did_key(66));
    // With a key and a service of its own it could go on to label things in their name.
    let mut one_more = wanted["verificationMethods"].clone();
    one_more["atproto_label"] = json!(did_key(66));
    let mut labels = service(is_pds, "https://new.test");
    labels["atproto_labeler"] = json!({"type": "AtprotoLabeler", "endpoint": "https://thief.test"});
    let mut no_spaces = wanted["verificationMethods"].clone();
    no_spaces
        .as_object_mut()
        .unwrap()
        .retain(|name, _| name == "atproto");
    let mut left = keys.clone();
    left.push(json!(theirs));
    let mut first = keys.clone();
    first.insert(0, json!(theirs));
    for (op, words) in [
        (
            with("services", service(is_pds, "https://thief.test")),
            "does not name this server",
        ),
        (
            with("services", service(is_pds, "https://new.test.thief.test")),
            "does not name this server",
        ),
        (
            with("services", service("Another", "https://new.test")),
            "not as one that has accounts",
        ),
        (with("services", json!({})), "does not name this server"),
        (
            with("verificationMethods", methods),
            "does not name the keys",
        ),
        (
            with("verificationMethods", no_spaces),
            "does not name the keys",
        ),
        (with("verificationMethods", one_more), "atproto_label"),
        (with("services", labels), "atproto_labeler"),
        (with("rotationKeys", json!(left)), &*theirs),
        (with("rotationKeys", json!(first)), &*theirs),
        (
            with("rotationKeys", json!([keys[0]])),
            "does not have this server's rotation key",
        ),
    ] {
        let sent = scene.submit(&server, &session, &op);
        sent.refused(400, "InvalidRequest", words);
    }
    // What is right, and signed by somebody who may not, or not for what the DID is now.
    let mut not_now = scene.signed(&wanted);
    not_now["prev"] = json!(null);
    let stale = scene.submit(&server, &session, &not_now);
    assert_eq!(stale.status, 400, "{}", stale.text());
    let nobodys = scene.signed_by(&key(66), &wanted);
    let nobodys = scene.submit(&server, &session, &nobodys);
    assert_eq!(nobodys.status, 400, "{}", nobodys.text());
    let ended = json!({"type": "plc_tombstone", "prev": not_now["prev"], "sig": "AAAA"});
    let ended = scene.submit(&server, &session, &ended);
    assert_eq!(ended.status, 400, "{}", ended.text());
    for body in [json!({}), json!({"operation": 7}), json!({"operation": {}})] {
        let answer = server.post(coming::SUBMIT, &session, &body);
        assert_eq!(answer.status, 400, "{body}: {}", answer.text());
    }

    // None of it was sent, and none is on its way.
    assert_eq!(scene.directory.log(&scene.did).len(), 1);
    assert!(
        scene
            .new_store()
            .before(&scene.did)
            .unwrap()
            .operation
            .is_none()
    );
    assert_eq!(scene.is_active(), Some(false));
    let activate = server.post_nothing(ACTIVATE, &session);
    activate.refused(400, "InvalidRequest", "https://old.test");
    scene
        .submit(&server, &session, &scene.signed(&wanted))
        .done();
    scene.is_here(&server);
}

/// The old server sends an operation of its own, past this one: it names this server, and a
/// key more. The account is here then, and its owner is told of the key.
#[test]
fn what_was_sent_past_this_server_makes_the_account_active_and_is_told() {
    let scene = Scene::new("past");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    scene.import(&server, &session).done();
    scene.bring_blobs(&server, &session);
    let mut wanted = server.get(WANTED, &session).done().json();
    let left = scene
        .old()
        .plc_rotation_key()
        .unwrap()
        .public()
        .to_did_key();
    let keys = wanted["rotationKeys"].as_array_mut().unwrap();
    keys.push(json!(left));
    // And a name that another account here has.
    let bob = scene.account("new.db", "bob.new.test", "new.test", &[]);
    wanted["alsoKnownAs"] = json!(["at://bob.new.test"]);
    let op = scene.signed(&wanted);
    scene.directory.take(&scene.did, coming::as_value(&op));
    server.post_nothing(ACTIVATE, &session).done();
    assert_eq!(scene.is_active(), Some(true));
    let log = server.log();
    says(
        &log,
        &format!("SEE TO THIS: whoever has {left} can take this account"),
    );
    says(&log, &format!("--drop-key {left}"));
    says(
        &log,
        "its DID says bob.new.test, and another account here has it",
    );
    let store = scene.new_store();
    assert_eq!(scene.at(&store).handle, None);
    let bob = store.account(&bob).unwrap().unwrap();
    assert_eq!(bob.handle.as_deref(), Some("bob.new.test"));
}

/// Whoever has the pass while the account comes gets no more than the tool has, and nothing
/// once it is here.
#[test]
fn a_session_of_a_door_is_none_of_the_account() {
    let scene = Scene::new("session");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    scene.import(&server, &session).done();
    let post = json!({
        "repo": scene.did, "collection": POST,
        "record": {"$type": POST, "text": "a lie", "createdAt": "2026-01-01T00:00:00Z"},
    });
    let refused = |what: &str, answer: coming::Answer| {
        assert!(
            [401, 403, 501].contains(&answer.status),
            "{what}: {} {}",
            answer.status,
            answer.text()
        );
    };
    let tries = |session: &str| {
        for (nsid, body) in [
            ("com.atproto.repo.createRecord", &post),
            (
                "com.atproto.server.createAppPassword",
                &json!({"name": "mine"}),
            ),
            (
                "com.atproto.identity.updateHandle",
                &json!({"handle": "x.new.test"}),
            ),
            ("com.atproto.identity.signPlcOperation", &json!({})),
            ("com.atproto.server.deactivateAccount", &json!({})),
            ("com.atproto.server.requestAccountDelete", &json!({})),
        ] {
            refused(nsid, server.post(nsid, session, body));
        }
        let aud = "com.atproto.server.getServiceAuth?aud=did:web:other.test&lxm=a.b.c";
        refused("a token", server.get(aud, session));
    };
    tries(&session);
    scene.bring_blobs(&server, &session);
    let op = scene.signed(&server.get(WANTED, &session).done().json());
    scene.submit(&server, &session, &op).done();
    tries(&session);
    let settings = json!({"preferences": []});
    refused(
        "settings",
        server.post(PUT_PREFERENCES, &session, &settings),
    );
    refused("a repo", scene.import(&server, &session));
    // The owner closes it, and it is over at once.
    server.get(SESSION, &session).done();
    scene
        .run(&["let-in", "new.db", &scene.did, "--close"], &[])
        .done();
    assert_ne!(server.get(SESSION, &session).status, 200);
    let body = json!({"identifier": scene.did, "password": pass});
    assert_ne!(server.post(SIGN_IN, "", &body).status, 200);
}
