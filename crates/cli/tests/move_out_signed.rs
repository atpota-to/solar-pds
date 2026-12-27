//! What a `move-out` signs and what it asks first: the new server's part goes into the DID and
//! the rest of it stays, all that is new is named before it is signed, and a move that would
//! lose something, or that is to a server that is not the one that was meant, is not begun.
//! And a server that is asked too much is waited for, by `move-in` as well.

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
use serde_json::{Value as Json, json};
use solarpds_repo::plc::{self, Service, State};
use solarpds_repo::{Curve, SigningKey};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const HERE: Where = Where {
    here: true,
    there: false,
    named_there: false,
};
const THERE: Where = Where {
    here: false,
    there: true,
    named_there: true,
};
const RECOMMENDED: &str = "com.atproto.identity.getRecommendedDidCredentials";

/// The owner changes the DID with this server's key.
fn changed(scene: &Scene, change: impl FnOnce(&mut State)) -> State {
    let mut state = scene.directory.state(&scene.did);
    change(&mut state);
    let prev = plc::cid(scene.directory.log(&scene.did).last().unwrap()).unwrap();
    let key = scene.here().plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &key).unwrap();
    scene.directory.take(&scene.did, op);
    state
}

fn did_key(seed: u8) -> String {
    let key = SigningKey::from_bytes(Curve::K256, &[seed; 32]).unwrap();
    key.public().to_did_key()
}

/// The other server recommends something else than it would.
fn recommends(scene: &Scene, change: impl Fn(&mut Json) + Send + 'static) {
    let other = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == RECOMMENDED).then(|| {
            let mut said = serde_json::from_slice(&other.answer(req).body).unwrap();
            change(&mut said);
            Reply::json(&said)
        })
    });
}

/// Keys that stand above this server's stay above the new one's, and those below stay below;
/// what the DID says that the new server knows nothing of stays; and what it adds is named.
#[test]
fn the_new_server_gets_the_place_of_this_one_and_no_other() {
    let scene = Scene::going("place");
    let (above, below) = (did_key(0x51), did_key(0x52));
    let was = changed(&scene, |state| {
        state.rotation_keys.insert(0, above.clone());
        state.rotation_keys.push(below.clone());
        state.also_known_as.push("https://mover.example".into());
        let kind = "AtprotoLabeler".to_owned();
        let endpoint = "https://labels.example".to_owned();
        let labeler = Service { kind, endpoint };
        state.services.push(("atproto_labeler".into(), labeler));
        let label = ("atproto_label".to_owned(), did_key(0x53));
        state.verification_methods.push(label);
    });
    let added = did_key(0x54);
    let extra = added.clone();
    recommends(&scene, move |said| {
        said["verificationMethods"]["guard"] = json!(extra);
        said["services"]["chat"] =
            json!({"type": "ChatServer", "endpoint": "https://chat.example"});
    });
    let said = scene.leave(&[]).done();
    let is = scene.directory.state(&scene.did);
    assert_eq!(is.pds(), Some(scene.other.url.as_str()), "{said}");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    let its = scene.other.store().plc_rotation_key().unwrap();
    let its = its.public().to_did_key();
    assert_eq!(is.rotation_keys, [above, its.clone(), below]);
    assert_eq!(is.also_known_as, was.also_known_as);
    for service in was.services.iter().skip(1) {
        assert!(is.services.contains(service), "{:?}", is.services);
    }
    let label = was.verification_methods.last().unwrap();
    assert!(is.verification_methods.contains(label));
    for what in [
        "does not say now:".to_owned(),
        format!("key  {its}, which can change all of this"),
        format!("key #guard  {added}"),
        "service #chat  ChatServer, https://chat.example".to_owned(),
    ] {
        says(&said, &what);
    }
    // What was so before is no news.
    assert!(
        !said.contains("labeler") && !said.contains("  handle"),
        "{said}"
    );
}

/// Whoever has this store's key can put a key of theirs into the DID, and at the new server
/// nobody would hear of it any more. The one question is of that too, and each key that goes
/// along is named.
#[test]
fn what_somebody_else_did_with_the_did_does_not_go_along_unasked() {
    let scene = Scene::going("goes-along");
    let (above, theirs) = (did_key(0x51), did_key(0x66));
    changed(&scene, |state| {
        state.rotation_keys.insert(0, above.clone());
        state.rotation_keys.push(theirs.clone());
    });
    let args = scene.out_args();
    let args: Vec<&str> = args.into_iter().filter(|arg| *arg != "--yes").collect();
    for _ in 0..2 {
        let said = scene.run(args.clone(), &[]).stopped(&[
            &format!("came: {above}, {theirs}"),
            "it goes along with",
            "--yes says it beforehand",
            "nothing was sent",
        ]);
        assert!(!said.contains("no recovery key"), "{said}");
    }
    assert_eq!(scene.other.asked("com.atproto.server.createAccount"), 0);
    let said = scene.leave(&[]).done();
    says(
        &said,
        &format!("each can change all of this. Are they yours?\n  {above}\n  {theirs}\n"),
    );
}

/// Nor where the move was sent before that, and was lost: it can never land then. Whoever gives
/// the same move again is asked, and whoever calls it off is told.
#[test]
fn what_somebody_else_did_since_a_move_was_lost_is_told_and_asked_about() {
    for is_called_off in [false, true] {
        let scene = Scene::going("lost-since");
        scene
            .directory
            .twist(|req| (req.method == "POST").then(Reply::nothing));
        scene.leave(&[]).stopped(&["is inactive here until it is"]);
        scene.directory.straight();
        changed(&scene, |state| {
            state.also_known_as.push("https://thief.test".into());
        });
        let word = "somebody has one of its keys";
        let said = if is_called_off {
            let args = ["move-out", "here.db", &scene.did, "--close", "--plc"];
            let args = [&args[..], &[&scene.directory.url]].concat();
            scene.run(args, &[]).done()
        } else {
            let mut args = scene.out_args();
            args.retain(|arg| *arg != "--yes");
            let asks = ["it goes along with", "nothing was sent", "is active here"];
            scene.run(args, &[]).stopped(&asks)
        };
        says(&said, "can never land");
        assert_eq!(said.matches(word).count(), 1, "{said}");
        let accounts = ["accounts", "here.db"].to_vec();
        says(&scene.run(accounts, &[]).done(), word);
        assert_eq!(active(&scene.here(), &scene.did), Some(true));
    }
}

/// A move takes long, and somebody else may change the DID in the middle of it. That is not
/// signed anew unseen, whatever was agreed to before.
#[test]
fn what_somebody_else_does_to_the_did_meanwhile_stops_the_move() {
    let scene = Scene::going("meanwhile");
    let mut state = scene.directory.state(&scene.did);
    state.rotation_keys.push(did_key(0x66));
    let prev = plc::cid(scene.directory.log(&scene.did).last().unwrap());
    let key = scene.here().plc_rotation_key().unwrap();
    let mut theirs = plc::sign(&state.operation(prev.as_ref()), &key);
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    scene.other.twist(move |req| {
        if req.nsid == RECOMMENDED
            && let Some(theirs) = theirs.take()
        {
            directory.take(&did, theirs);
        }
        None
    });
    scene.leave(&[]).stopped(&[
        "was changed by somebody else at this moment",
        "is active here",
    ]);
    assert_eq!(scene.directory.log(&scene.did).len(), 2);
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    // The next one tells of it, and goes on.
    says(
        &scene.leave(&[]).done(),
        &format!("came: {}", did_key(0x66)),
    );
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
}

/// The owner may change it meanwhile too, with `plc change` in another terminal. That is nobody
/// else's, and goes along.
#[test]
fn what_the_owner_does_to_the_did_meanwhile_goes_along() {
    let scene = Scene::going("meanwhile-own");
    let mine = did_key(0x51);
    let mut args = vec!["plc", "change", "here.db", &scene.did];
    args.extend(["--recovery-key", &mine, "--plc", &scene.directory.url]);
    let mut own = Some(solarpds(&scene.dir, &args));
    scene.other.twist(move |req| {
        if req.nsid == RECOMMENDED
            && let Some(mut own) = own.take()
        {
            Ran::of(&own.output().unwrap()).done();
        }
        None
    });
    let said = scene.leave(&[]).done();
    assert!(!said.contains("somebody"), "{said}");
    let is = scene.directory.state(&scene.did);
    assert_eq!(is.pds(), Some(scene.other.url.as_str()));
    assert_eq!(is.rotation_keys.first(), Some(&mine));
    assert_eq!(scene.directory.log(&scene.did).len(), 3);
}

/// Whoever runs the new server chose each word of what it recommends, and all of that is shown
/// before it is signed. What would drive the terminal, or look like something else than it is,
/// is refused, wherever it stands.
#[test]
fn nothing_that_a_new_server_recommends_drives_the_terminal() {
    const FORGED: &str = "x\u{1b}]52;c;Y3VybA==\u{7}\u{1b}[2J\u{202e}\nsolarpds: all went well";
    let other = |kind: &str, at: &str| json!({ "type": kind, "endpoint": at });
    let wants: [(&str, &str, Json); 9] = [
        (
            "services",
            "atproto_pds",
            other("AtprotoPersonalDataServer", FORGED),
        ),
        ("services", "other", other("Other", FORGED)),
        ("services", "other", other(FORGED, "https://a.test")),
        ("services", FORGED, other("Other", "https://a.test")),
        ("verificationMethods", FORGED, json!(did_key(0x65))),
        ("verificationMethods", "other", json!(FORGED)),
        ("alsoKnownAs", "", json!(["at://mover.test", FORGED])),
        ("alsoKnownAs", "", json!([format!("at://{FORGED}")])),
        ("rotationKeys", "", json!([did_key(0x65), FORGED])),
    ];
    for (n, (field, name, value)) in wants.into_iter().enumerate() {
        let scene = Scene::going(&format!("unseen-{n}"));
        let operations = scene.directory.log(&scene.did).len();
        recommends(&scene, move |said| match name {
            "" => said[field] = value.clone(),
            name => said[field][name] = value.clone(),
        });
        let said = scene
            .leave(&[])
            .stopped(&["is not signed: ", r"\u{1b}[2J\u{202e}\n"]);
        let is_raw = |c: char| c != '\n' && solarpds_syntax::is_unseen(c);
        assert!(!said.contains(is_raw), "{field} {name:?}: {said:?}");
        assert!(
            !said.contains("\nsolarpds: all went well"),
            "{field}: {said:?}"
        );
        assert_eq!(scene.directory.log(&scene.did).len(), operations, "{field}");
    }
}

/// So is what an old server signed, where that is not what it was asked for.
#[test]
fn nor_does_an_operation_that_an_old_server_signed() {
    let scene = Scene::coming("unseen-signed");
    scene.copy().done();
    let old = scene.other.clone();
    scene.other.twist(move |req| {
        (req.nsid == "com.atproto.identity.signPlcOperation").then(|| {
            let mut said: Json = serde_json::from_slice(&old.answer(req).body).unwrap();
            let keys = said["operation"]["rotationKeys"].as_array_mut().unwrap();
            keys.push(json!("did:key:\u{1b}[2J\u{202e}"));
            Reply::json(&said)
        })
    });
    let said = scene.finish().stopped(&[
        "does not say what was asked of it",
        r"did:key:\u{1b}[2J\u{202e}",
    ]);
    assert!(!said.contains(['\u{1b}', '\u{202e}']), "{said:?}");
}

/// A server that names another address than the one it was given is not taken for that one,
/// unless whoever moves says so.
#[test]
fn a_server_that_goes_by_another_address_is_asked_about() {
    let scene = Scene::going("address");
    recommends(&scene, |said| {
        said["services"]["atproto_pds"]["endpoint"] = json!("https://elsewhere.example");
    });
    let why = scene.leave(&[]).stopped(&[
        "is to name https://elsewhere.example, and not http://127.0.0.1",
        "--address-in-did https://elsewhere.example",
    ]);
    assert_eq!(whereabouts(&scene), HERE, "{why}");
    let said = scene.leave(&["--address-in-did", "https://elsewhere.example"]);
    let said = said.done();
    let named = scene.directory.endpoint(&scene.did);
    assert_eq!(named, "https://elsewhere.example", "{said}");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
}

/// A handle that is a name of this server's stays here, so another has to be given.
#[test]
fn a_handle_that_is_this_servers_does_not_go_along() {
    let scene = Scene::going("below");
    changed(&scene, |state| {
        state.also_known_as = vec!["at://mover.here.test".into()];
    });
    let why = scene.leave(&[]).stopped(&[
        "the handle mover.here.test belongs to this server and does not go along",
        "--handle",
    ]);
    assert_eq!(whereabouts(&scene), HERE, "{why}");
    assert_eq!(scene.other.asked("com.atproto.server.createAccount"), 0);
    let said = scene.leave(&["--handle", "mover.test"]).done();
    assert_eq!(whereabouts(&scene), THERE, "{said}");
    says(&said, "handle  mover.test, and not mover.here.test");
}

/// A picture that is not here is told of before anything is sent.
#[test]
fn a_blob_that_is_not_here_stops_a_move_unless_it_is_to() {
    let scene = Scene::going("missing");
    let store = scene.here();
    let who = store.account(&scene.did).unwrap().unwrap();
    drop(store);
    // As an import leaves a record whose picture never came.
    let blob = solarpds_drisl::Cid::of_raw(b"a picture");
    let db = rusqlite::Connection::open(scene.dir.file("here.db")).unwrap();
    db.execute(
        "INSERT INTO record_blob (account, cid, collection, rkey, mime) \
         VALUES (?1, ?2, 'a.b.c', 'x', 'image/png')",
        (who.id, blob.as_bytes().as_slice()),
    )
    .unwrap();
    let why = scene.leave(&[]).stopped(&[
        "1 of the blobs that",
        "are not here, and would be missing there: --leave-missing-blobs moves without them",
    ]);
    assert_eq!(whereabouts(&scene), HERE, "{why}");
    assert_eq!(scene.other.asked("com.atproto.server.createAccount"), 0);
    let said = scene.leave(&["--leave-missing-blobs"]).done();
    assert_eq!(whereabouts(&scene), THERE, "{said}");
}

/// Without TLS nobody is asked who is not on this machine or at home, unless that is said, and
/// what is no address is not asked at all.
#[test]
fn only_an_address_is_asked_and_without_tls_only_one_at_home() {
    let scene = Scene::going("http");
    let mut args: Vec<String> = scene.out_args().iter().map(|&arg| arg.into()).collect();
    let mut to = |to: &str| {
        args[4] = to.to_owned();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        scene.run(args, &[])
    };
    to("http://pds.example").stopped(&["asked with https://", "--allow-http has it asked"]);
    for odd in [
        "https://pds.example/xrpc",
        "https://name@pds.example",
        "https://pds.ex\u{430}mple",
        "pds.example",
        "https://pds.example\u{202e}",
        "",
    ] {
        let why = to(odd).stopped(&["which is not a server's address"]);
        assert!(!why.contains('\u{202e}'), "{why}");
    }
    assert_eq!(whereabouts(&scene), HERE);
}

/// Answers the first of these requests as one that comes too soon.
fn too_soon(scene: &Scene, nsid: &'static str, again: Option<u32>) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let asked = count.clone();
    scene.other.twist(move |req| {
        let is_first = req.nsid == nsid && asked.fetch_add(1, Ordering::SeqCst) == 0;
        is_first.then(|| Reply::too_much(again))
    });
    count
}

/// A server that is asked too much says when it may be asked again, and is asked again then.
/// Nothing is taken for missing because of that.
#[test]
fn a_server_that_is_asked_too_much_is_waited_for() {
    let scene = Scene::going("too-much");
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[FAR], false);
    write(&scene.here(), &scene.did, &own, "one", "x", &[b"a picture"]);
    let asked = too_soon(&scene, "com.atproto.repo.importRepo", Some(1));
    let said = scene.leave(&[]).done();
    says(&said, "it is asked again in 1 seconds, as it says");
    assert!(asked.load(Ordering::SeqCst) > 1);
    assert_eq!(whereabouts(&scene), THERE, "{said}");

    // And home again.
    too_soon(&scene, "com.atproto.space.listSpaces", Some(1));
    let said = scene.copy().done();
    says(&said, "it is asked again in 1 seconds, as it says");
    let asked = too_soon(&scene, "com.atproto.identity.signPlcOperation", Some(4000));
    // Nobody waits longer than an hour.
    let why = scene.finish();
    let why = why.stopped(&[
        "ask again in 4000 seconds",
        "run this same command again then",
    ]);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "{why}");
    straight(&scene);
    let said = scene.finish().done();
    assert_eq!(whereabouts(&scene), HERE, "{said}");
    assert_eq!(notes(&scene.here(), &scene.did, &own), ["one"]);
}

/// One that says so and not until when is not asked again and again, and a blob that it does
/// not give because of that is not counted as one that it does not have.
#[test]
fn a_server_that_does_not_say_when_stops_the_move() {
    let scene = Scene::coming("too-much-in");
    let own = scene.own();
    let store = scene.other.store();
    found(&store, &scene.did, &own, &[FAR], false);
    write(&store, &scene.did, &own, "one", "x", &[b"a picture"]);
    drop(store);
    let asked = too_soon(&scene, "com.atproto.space.getBlob", None);
    let why = scene.run(scene.in_args(), &["--leave-missing-blobs"]);
    let why = why.stopped(&["RateLimitExceeded"]);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "{why}");
    let said = scene.copy().done();
    assert!(!said.contains("missing"), "{said}");
}
