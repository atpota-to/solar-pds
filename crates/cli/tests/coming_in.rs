//! An account comes in over the network, the whole way as tools go it, against the program
//! as it serves.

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
    ACTIVATE, Answer, CAR, CREATE, HANDLE, HERE, IMPORT, JSON, PREFERENCES, PUT_PREFERENCES,
    SESSION, SIGN_IN, STATUS, SUBMIT, Scene, Serving, UPLOAD, WANTED, access, did_key,
};
use mover::{Ran, Reply, says};
use serde_json::json;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

/// Stops a program that this test has started, as a power cut does.
fn stop(process: u32) {
    let mut kill = std::process::Command::new("kill");
    let done = kill.args(["-9", &process.to_string()]).status();
    assert!(done.unwrap().success());
}

/// The calls of goat's `account migrate`, in its order and with what it sends, and then what
/// everybody sees.
#[test]
fn an_account_comes_in_as_goat_brings_it() {
    let scene = Scene::new("goat");
    let mine = did_key(1);
    let server = scene.serve();
    let pass = scene.pass(&["--recovery-key", &mine]);
    let did = scene.did.as_str();

    let about = server.get("com.atproto.server.describeServer", "").done();
    assert_eq!(about.json()["did"], json!(format!("did:web:{HERE}")));
    let made = scene.create(&server, &pass).done();
    assert_eq!(made.json()["did"], json!(did));
    assert!(made.json().get("didDoc").is_none(), "{}", made.text());
    // It signs in with the token that it has already.
    let body = json!({"identifier": did, "password": pass});
    let session = server.post(SIGN_IN, &access(&made), &body).done();
    assert_eq!(session.json()["active"], json!(false));
    let session = access(&session);
    assert_eq!(scene.is_active(), Some(false));
    // Whether there is an account that is half made is asked without a token.
    let there = format!("com.atproto.sync.getRepoStatus?did={did}");
    let there = server.get(&there, "").done().json();
    assert_eq!(
        (&there["active"], &there["status"]),
        (&json!(false), &json!("deactivated"))
    );

    let status = server.get(STATUS, &session).done().json();
    assert_eq!(status["indexedRecords"], 0, "{status}");
    scene.import(&server, &session).done();
    let settings = json!({"preferences": [
        {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true},
        {"$type": "app.bsky.actor.defs#personalDetailsPref", "birthDate": "1980-01-02T00:00:00.000Z"},
        {"$type": "app.bsky.actor.defs#declaredAgePref", "isOverAge18": true},
    ]});
    server.post(PUT_PREFERENCES, &session, &settings).done();
    let status = server.get(STATUS, &session).done().json();
    assert_eq!(
        status,
        json!({
            "activated": false, "validDid": false,
            "repoCommit": status["repoCommit"], "repoRev": status["repoRev"],
            "repoBlocks": status["repoBlocks"], "indexedRecords": 2, "privateStateValues": 3,
            "expectedBlobs": 1, "importedBlobs": 0,
        })
    );
    assert_eq!(scene.bring_blobs(&server, &session), 1);
    let status = server.get(STATUS, &session).done().json();
    assert_eq!(status["importedBlobs"], 1);

    let wanted = server.get(WANTED, &session).done().json();
    assert_eq!(wanted["alsoKnownAs"], json!([format!("at://{HANDLE}")]));
    assert_eq!(wanted["rotationKeys"][0], json!(mine));
    assert_eq!(wanted["rotationKeys"].as_array().unwrap().len(), 2);
    assert_eq!(
        wanted["services"],
        json!({"atproto_pds": {
            "type": "AtprotoPersonalDataServer", "endpoint": format!("https://{HERE}"),
        }})
    );
    let op = scene.signed(&wanted);
    scene.submit(&server, &session, &op).done();
    // It is active with that, before the tool asks for it.
    scene.is_here(&server);
    server.post_nothing(ACTIVATE, &session).done();
    scene.is_here(&server);

    let status = server.get(STATUS, &session).done().json();
    assert_eq!(
        (&status["activated"], &status["validDid"]),
        (&json!(true), &json!(true))
    );
    let who = server.get(SESSION, &session).done().json();
    assert_eq!(
        (&who["handle"], &who["active"]),
        (&json!(HANDLE), &json!(true))
    );
    assert_eq!(who["didDoc"]["id"], json!(did));
    // The birth date is here, and is given to no session. How old they are is.
    let kept = scene.new_store();
    let kept = kept.preferences(&scene.at(&kept)).unwrap().unwrap();
    assert!(String::from_utf8_lossy(&kept).contains("1980-01-02"));
    let shown = server.get(PREFERENCES, &session);
    shown.refused(403, "Forbidden", "not any more");

    server.says("somebody signed in with its pass, for the first time");
    server.says("2 records");
    server.says("is active here");
    let log = server.log();
    assert!(!log.contains(&pass) && !log.contains(&session), "{log}");
}

/// The steps of a tool, each with what it needs of those before it.
const STEPS: [&str; 7] = [
    CREATE,
    IMPORT,
    PUT_PREFERENCES,
    UPLOAD,
    WANTED,
    SUBMIT,
    ACTIVATE,
];

/// Goes the steps of a tool as far as `until`, and gives the session if it got one.
fn goes(scene: &Scene, server: &Serving, pass: &str, until: &str) -> Option<String> {
    let mut session = None;
    let mut wanted = json!({});
    for step in STEPS {
        let token = session.clone().unwrap_or_default();
        match step {
            CREATE => {
                scene.create(server, pass).done();
                session = Some(scene.sign_in(server, pass));
            }
            IMPORT => drop(scene.import(server, &token).done()),
            PUT_PREFERENCES => {
                let settings = json!({"preferences": []});
                server.post(PUT_PREFERENCES, &token, &settings).done();
            }
            UPLOAD => drop(scene.bring_blobs(server, &token)),
            WANTED => wanted = server.get(WANTED, &token).done().json(),
            SUBMIT => drop(scene.submit(server, &token, &scene.signed(&wanted)).done()),
            _ => drop(server.post_nothing(ACTIVATE, &token).done()),
        }
        if step == until {
            break;
        }
    }
    session
}

/// The machine is cut off after each step, and the tool begins again from the start. A
/// session from before is good for as long as the door is.
#[test]
fn a_tool_begins_again_after_a_stop_at_every_step() {
    let scene = Scene::new("stops");
    let pass = scene.pass(&["--recovery-key", &did_key(1)]);
    for until in &STEPS[..5] {
        let server = scene.serve();
        let session = goes(&scene, &server, &pass, until).unwrap();
        assert_eq!(scene.is_active(), Some(false), "{until}");
        drop(server);
        let server = scene.serve();
        server.get(SESSION, &session).done();
        assert_eq!(scene.is_active(), Some(false), "{until}");
    }
    let server = scene.serve();
    goes(&scene, &server, &pass, ACTIVATE).unwrap();
    drop(server);
    let server = scene.serve();
    scene.is_here(&server);
    // From here on there is nothing to begin again.
    let again = scene.create(&server, &pass);
    let again = again.refused(400, "AlreadyExists", "active here already");
    // But the old server may not know, if the tool was stopped right before the end.
    let last_step = "goat account deactivate";
    says(&again.text(), last_step);
    let accounts = mover::solarpds(&scene.dir, &["accounts", "new.db"]).output();
    says(&Ran::of(&accounts.unwrap()).done(), last_step);
    let session = scene.sign_in(&server, &pass);
    server.post_nothing(ACTIVATE, &session).done();
    let import = scene.import(&server, &session);
    import.refused(403, "Forbidden", "not any more");
    scene.is_here(&server);
    // The DID was changed once.
    assert_eq!(scene.directory.log(&scene.did).len(), 2);
}

/// What the directory does with what it is sent while the machine is cut off.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    /// It never came.
    Before,
    /// It has taken it, and nobody heard so.
    After,
}

/// The machine is cut off while the operation is sent. Whether it came or not, the tool can
/// go on with the same operation, and can begin again from the start.
#[test]
fn the_machine_is_cut_off_while_the_operation_is_sent() {
    for cut in [Cut::Before, Cut::After] {
        for from_start in [false, true] {
            let scene = Scene::new("sent");
            let pass = scene.pass(&[]);
            let server = scene.serve();
            let session = goes(&scene, &server, &pass, WANTED).unwrap();
            let op = scene.signed(&server.get(WANTED, &session).json());
            let process = server.process();
            let directory = scene.directory.clone();
            scene.directory.twist(move |req| {
                if req.method != "POST" {
                    return None;
                }
                if cut == Cut::After {
                    assert_eq!(directory.answer(req).status, 200);
                }
                stop(process);
                Some(Reply::of(502, "text/plain", Vec::new()))
            });
            let sent = json!({"operation": op}).to_string();
            let sent = Some((JSON, sent.as_bytes()));
            let mut cut_off = server.send(("POST", SUBMIT), Some(&session), sent);
            let mut nothing = Vec::new();
            let _ = cut_off.read_to_end(&mut nothing);
            assert!(nothing.is_empty(), "{cut:?}");
            drop(server);
            scene.directory.straight();
            assert_eq!(scene.is_active(), Some(false), "{cut:?}");
            assert!(
                scene
                    .new_store()
                    .before(&scene.did)
                    .unwrap()
                    .operation
                    .is_some()
            );

            let server = scene.serve();
            if !from_start {
                scene.submit(&server, &session, &op).done();
            } else if cut == Cut::Before {
                goes(&scene, &server, &pass, ACTIVATE).unwrap();
            } else {
                // It has landed, which is found out as soon as anybody asks.
                let again = scene.create(&server, &pass);
                again.refused(400, "AlreadyExists", "active here already");
            }
            scene.is_here(&server);
            assert_eq!(scene.directory.log(&scene.did).len(), 2);
        }
    }
}

/// The directory takes the operation, and whoever asks hears nothing, or an error, or is
/// shown the DID as it was.
#[test]
fn an_answer_of_the_directory_that_is_lost_or_late_is_no_answer() {
    for lost in ["the answer", "all after it"] {
        let scene = Scene::new("lost");
        let pass = scene.pass(&[]);
        let server = scene.serve();
        let session = goes(&scene, &server, &pass, WANTED).unwrap();
        let op = scene.signed(&server.get(WANTED, &session).json());
        let directory = scene.directory.clone();
        let mut has_come = false;
        scene.directory.twist(move |req| {
            if req.method == "POST" {
                has_come = true;
                assert_eq!(directory.answer(req).status, 200);
                return Some(Reply::of(500, "text/plain", Vec::new()));
            }
            let is_lost = has_come && lost == "all after it";
            is_lost.then(|| Reply::of(500, "text/plain", Vec::new()))
        });
        let sent = scene.submit(&server, &session, &op);
        if lost == "the answer" {
            sent.done();
        } else {
            let wait = sent.header("retry-after").map(str::to_owned);
            assert_eq!(
                (sent.status, wait.as_deref()),
                (503, Some("30")),
                "{}",
                sent.text()
            );
            assert_eq!(scene.is_active(), Some(false));
            // Nothing else is let go on meanwhile, but the repo that is here already.
            scene.import(&server, &session).done();
            scene.write("three", &json!({"text": "three"}));
            let other = scene.import(&server, &session);
            assert_ne!(other.status, 200, "{}", other.text());
            scene.directory.straight();
            server.post_nothing(ACTIVATE, &session).done();
        }
        scene.is_here(&server);
        assert_eq!(scene.directory.log(&scene.did).len(), 2);
    }
}

/// The directory says no, and shows that it has not taken it: nothing is on its way, and a
/// better one goes.
#[test]
fn an_operation_that_the_directory_refuses_changes_nothing() {
    let scene = Scene::new("refused");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let session = goes(&scene, &server, &pass, WANTED).unwrap();
    let op = scene.signed(&server.get(WANTED, &session).json());
    scene.directory.twist(|req| {
        let is_sent = req.method == "POST";
        is_sent.then(|| Reply::error(400, "Refused", "rate limited, or some such"))
    });
    let sent = scene.submit(&server, &session, &op);
    assert!([400, 503].contains(&sent.status), "{}", sent.text());
    says(&sent.text(), "rate limited, or some such");
    assert_eq!(scene.is_active(), Some(false));
    scene.directory.straight();
    goes(&scene, &server, &pass, ACTIVATE).unwrap();
    scene.is_here(&server);
}

/// A PNG that an app once sent as a JPEG is one in the records that name it, and one of those
/// may be in a space, where only its owner finds out that it cannot be saved any more.
#[test]
fn what_a_move_brings_is_what_the_server_before_called_it() {
    let scene = Scene::new("called");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    let file = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01";
    let sent = Some(("image/jpeg", &file[..]));
    let kept = server.ask(("POST", UPLOAD), Some(&session), sent).done();
    assert_eq!(kept.json()["blob"]["mimeType"], "image/jpeg");
}

/// Every call twice, one right after the other, as a tool does that lost an answer.
#[test]
fn the_same_call_twice_is_the_same_as_once() {
    let scene = Scene::new("twice");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let first = access(&scene.create(&server, &pass).done());
    let key = scene
        .new_store()
        .signing_key_public(&scene.at(&scene.new_store()))
        .unwrap();
    let session = access(&scene.create(&server, &pass).done());
    let store = scene.new_store();
    assert_eq!(store.signing_key_public(&scene.at(&store)).unwrap(), key);
    // Both are of the same door.
    server.get(SESSION, &first).done();
    scene.import(&server, &session).done();
    scene.import(&server, &session).done();
    assert_eq!(server.log().matches("its repo is here").count(), 1);
    assert_eq!(scene.bring_blobs(&server, &session), 1);
    let picture = Some(("image/png", &scene.picture[..]));
    server.ask(("POST", UPLOAD), Some(&session), picture).done();
    let wanted = server.get(WANTED, &session).done().json();
    assert_eq!(server.get(WANTED, &session).done().json(), wanted);
    let op = scene.signed(&wanted);
    scene.submit(&server, &session, &op).done();
    scene.submit(&server, &session, &op).done();
    // The account is here, and asks for no other operation any more.
    let another = scene.submit(&server, &session, &scene.signed(&wanted));
    another.refused(403, "Forbidden", "not any more");
    server.post_nothing(ACTIVATE, &session).done();
    server.post_nothing(ACTIVATE, &session).done();
    scene.is_here(&server);
    // Whoever has the pass can ask that as often as they like.
    server.says("goat account deactivate");
    let log = server.log();
    let times = log.matches("the account is active here").count();
    assert!(times < 3, "{log}");
}

/// The old server asks the directory itself, and signs on what that says by then: this one may
/// have asked a moment before somebody else did something with the DID.
#[test]
fn an_operation_that_follows_one_from_a_moment_ago_is_taken() {
    let scene = Scene::new("moment");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    scene.import(&server, &session).done();
    assert_eq!(scene.bring_blobs(&server, &session), 1);
    let wanted = server.get(WANTED, &session).done().json();
    let handle = format!("at://{HANDLE}");
    let since = json!({"alsoKnownAs": [handle, "https://me.example.org"]});
    let since = coming::as_value(&scene.signed(&since));
    scene.directory.take(&scene.did, since);
    scene
        .submit(&server, &session, &scene.signed(&wanted))
        .done();
    scene.is_here(&server);
}

/// Two tools with the same pass, each from its beginning to its end. One of them may be told
/// to wait, or that all is done, and nothing that is wrong.
#[test]
fn two_tools_at_once_bring_one_account() {
    let scene = Scene::new("two");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let patient = |what: &dyn Fn() -> Answer| loop {
        let answer = what();
        if answer.status != 503 {
            return answer;
        }
        assert!(answer.header("retry-after").is_some(), "{answer:?}");
        std::thread::sleep(Duration::from_millis(20));
    };
    let tool = || {
        let made = patient(&|| scene.create(&server, &pass));
        if made.status != 200 {
            made.refused(400, "AlreadyExists", "active here already");
            return;
        }
        let session = access(&made);
        // Whatever the other has finished is refused here from then on.
        let is_over = |answer: &Answer| match answer.status {
            200 => false,
            _ => {
                answer.clone().refused(403, "Forbidden", "not any more");
                true
            }
        };
        if is_over(&patient(&|| scene.import(&server, &session))) {
            return;
        }
        let picture = Some(("*/*", &scene.picture[..]));
        patient(&|| server.ask(("POST", UPLOAD), Some(&session), picture)).done();
        let wanted = patient(&|| server.get(WANTED, &session));
        if is_over(&wanted) {
            return;
        }
        let op = scene.signed(&wanted.json());
        if op["prev"] == json!(null) || !is_over(&patient(&|| scene.submit(&server, &session, &op)))
        {
            patient(&|| server.post_nothing(ACTIVATE, &session)).done();
        }
    };
    std::thread::scope(|all| {
        all.spawn(tool);
        all.spawn(tool);
    });
    scene.is_here(&server);
    assert_eq!(scene.directory.log(&scene.did).len(), 2);
    let log = server.log();
    assert!(
        !log.contains("panicked") && !log.contains("Internal"),
        "{log}"
    );
}

/// A repo of many records is taken in while everybody else is answered.
#[test]
fn others_are_answered_while_a_large_repo_is_taken_in() {
    let scene = Scene::new("large");
    let pass = scene.pass(&[]);
    let server = scene.serve();
    let session = access(&scene.create(&server, &pass).done());
    drop(server);
    let large = common::Repo::build(&scene.did, 10_000, 1);
    let key = json!({"verificationMethods": {"atproto": large.key.public().to_did_key()}});
    let op = scene.signed(&key);
    scene.directory.take(&scene.did, coming::as_value(&op));
    let server = scene.serve();
    let car = large.car();
    let there = format!("com.atproto.sync.getRepoStatus?did={}", scene.did);
    let has_come = AtomicBool::new(false);
    std::thread::scope(|all| {
        all.spawn(|| {
            let sent = Some((CAR, &car[..]));
            server.ask(("POST", IMPORT), Some(&session), sent).done();
            has_come.store(true, Relaxed);
        });
        let mut answered = 0;
        while !has_come.load(Relaxed) {
            server.get(&there, "").done();
            answered += 1;
        }
        assert!(answered > 3, "{answered}");
    });
    let status = server.get(STATUS, &session).done().json();
    assert_eq!(status["indexedRecords"], json!(10_001));
}
