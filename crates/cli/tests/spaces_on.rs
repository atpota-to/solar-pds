//! `solarpds spaces on`: an account that was made before there were spaces is
//! given what others need to read what it writes in them, whatever the PLC
//! directory, the power or another command does meanwhile.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod spaces_command;

use common::TempDir;
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey, document_key};
use solarpds_store::PowerState;
use spaces_command::{
    Get, Old, Post, directory, events_after, fine, is_on, kem_of, key, now_micros, old, program,
    refused, solarpds, stands, store, text, the,
};
use std::process::Child;
use std::sync::{Arc, Barrier, Mutex};

/// What the last operation has, without what is another in every one.
fn fields(op: &Value) -> Vec<(String, Value)> {
    let Value::Map(fields) = op else { panic!() };
    fields
        .iter()
        .filter(|(name, _)| !["sig", "prev"].contains(&name.0.as_str()))
        .map(|(name, value)| (name.0.clone(), value.clone()))
        .collect()
}

/// The DID gets the key, by one operation that has everything else as it was,
/// and the store the document. What is on is left alone from then on.
#[test]
fn the_did_is_given_the_key_and_nothing_else_of_it_changes() {
    let dir = TempDir::new("spaces-on");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let bob = old(&dir, &directory, 4, true, None);
    let before = directory.state(&alice.did);
    let last = plc::cid(&directory.log(&alice.did)[0]).unwrap();
    let (.., seen) = stands(&dir, &alice.did);
    assert!(!is_on(&dir, &alice.did));

    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
    let said = fine(&dir, &on);
    assert!(
        said.contains(&format!("the spaces of {} are on", alice.did)),
        "{said}"
    );
    let kem = kem_of(&dir, &alice.did).unwrap();
    assert!(kem.starts_with("did:key:zDn"), "{kem}");
    assert!(said.contains(&kem), "{said}");

    // One operation more, which is the last with the key added.
    let log = directory.log(&alice.did);
    assert_eq!(log.len(), 2);
    let public = solarpds_repo::PublicKey::from_did_key(&kem).unwrap();
    let wanted = before.clone().with_method("atproto_kem", &public);
    assert_ne!(wanted, before);
    assert_eq!(fields(&log[1]), fields(&wanted.operation(None)));
    assert_eq!(log[1].get("prev"), Some(&Value::Text(last.to_string())));
    let rotation = store(&dir).plc_rotation_key().unwrap().public();
    assert_eq!(
        plc::signed_by(&before.rotation_keys, &log[1]),
        Ok(rotation.to_did_key().as_str())
    );

    // The store has the document that makes, and says so to those who listen.
    assert!(is_on(&dir, &alice.did));
    let (document, handle, secret, _) = stands(&dir, &alice.did);
    let document = Value::decode(&document.unwrap()).unwrap();
    assert_eq!(document, plc::document(&alice.did, &wanted));
    assert_eq!(handle.as_deref(), Some("a3.example.com"));
    assert_eq!(events_after(&dir, seen), ["#identity"]);
    // The key is for this alone, and its secret half is said to nobody.
    assert_ne!(secret, Some(alice.signing.to_bytes()));
    let hex: String = secret.unwrap().iter().map(|b| format!("{b:02x}")).collect();
    assert!(!said.contains(&hex));
    // Nothing of anybody else's.
    assert!(!is_on(&dir, &bob.did));
    assert_eq!(directory.log(&bob.did).len(), 1);

    // Again, and nothing changes, here or there.
    let stood = stands(&dir, &alice.did);
    let said = fine(&dir, &on);
    assert!(
        said.contains("already") && said.contains("nothing was changed"),
        "{said}"
    );
    assert_eq!(stands(&dir, &alice.did), stood);
    assert_eq!(directory.inside().posts, 1);
    assert_eq!(directory.log(&alice.did), log);
}

/// A DID that came from another server names the key of that one, which this
/// one has no secret half of. So does one whose document here is old.
#[test]
fn a_did_that_names_another_servers_key_is_put_right() {
    let dir = TempDir::new("spaces-on-repair");
    let directory = directory();
    let theirs = SigningKey::from_bytes(Curve::P256, &[9; 32]).unwrap();
    let alice = old(&dir, &directory, 3, true, Some(&theirs));
    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
    fine(&dir, &on);
    let kem = kem_of(&dir, &alice.did).unwrap();
    assert_ne!(kem, theirs.public().to_did_key());
    let named = |state: &State| {
        let methods = state.verification_methods.iter();
        let kem = methods.filter(|(name, _)| name == "atproto_kem");
        kem.map(|(_, key)| key.clone()).collect::<Vec<_>>()
    };
    assert_eq!(
        named(&directory.state(&alice.did)),
        std::slice::from_ref(&kem)
    );
    assert!(is_on(&dir, &alice.did));

    // Somebody puts another in its place, and the store has not heard of it: it
    // takes itself to be on. It is put right with the same key, and word goes
    // out once more.
    let state = directory
        .state(&alice.did)
        .with_method("atproto_kem", &theirs.public());
    let last = plc::cid(directory.log(&alice.did).last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&last)), &alice.recovery).unwrap();
    assert!(directory.inside().take(&alice.did, op));
    let (.., seen) = stands(&dir, &alice.did);
    fine(&dir, &on);
    assert_eq!(
        named(&directory.state(&alice.did)),
        std::slice::from_ref(&kem)
    );
    assert_eq!(kem_of(&dir, &alice.did), Some(kem));
    assert_eq!(events_after(&dir, seen), ["#identity"]);
}

/// Whatever goes wrong on the way there, nothing has changed, and the same
/// command does it once it can.
#[test]
fn a_directory_that_fails_or_lies_is_sent_nothing() {
    let dir = TempDir::new("spaces-on-lies");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let other = old(&dir, &directory, 4, true, None);
    let stood = stands(&dir, &alice.did);
    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];

    // Nobody there.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let nobody = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let said = refused(
        &dir,
        &["spaces", "on", "s.db", &alice.did, "--plc", &nobody],
    );
    assert!(
        said.contains("Nothing was changed: run this again"),
        "{said}"
    );
    assert_eq!(stands(&dir, &alice.did), stood);

    let mut bytes = Vec::new();
    let others = Value::Array(directory.log(&other.did));
    assert!(others.encode(&mut bytes));
    let mut others = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut others).unwrap();
    // The account's own operation, with something in it that nobody signed.
    let forged = {
        let mut bytes = Vec::new();
        assert!(Value::Array(directory.log(&alice.did)).encode(&mut bytes));
        let mut json = Vec::new();
        solarpds_drisl::to_json(&bytes, &mut json).unwrap();
        String::from_utf8(json)
            .unwrap()
            .replace("a3.example.com", "a5.example.com")
            .into_bytes()
    };
    for (get, why) in [
        (Get::Only(500), "500"),
        (Get::Only(404), "404"),
        (
            Get::Gives(b"<html>hello</html>".to_vec()),
            "did not give a list",
        ),
        (Get::Gives(b"[]".to_vec()), "not one chain"),
        (Get::Gives(others), "genesis of"),
        (Get::Gives(forged), "signature"),
    ] {
        directory.inside().get = get;
        let said = refused(&dir, &on);
        assert!(said.contains(why), "{said}");
        assert!(said.contains("Nothing was changed"), "{said}");
        assert_eq!(stands(&dir, &alice.did), stood);
    }
    directory.inside().get = Get::Usual;
    assert_eq!(directory.inside().posts, 0);
    fine(&dir, &on);
    assert_eq!(directory.inside().posts, 1);
    assert!(is_on(&dir, &alice.did));
}

/// What the directory answers to an operation says little of whether it took
/// it. What it has afterwards is what counts, and the same command goes on from
/// there, with the same key.
#[test]
fn an_operation_is_sent_once_whatever_is_answered() {
    let dir = TempDir::new("spaces-on-answers");
    let directory = directory();
    let on = |did: &str| -> [String; 6] {
        ["spaces", "on", "s.db", did, "--plc", &directory.url].map(str::to_owned)
    };
    let run = |did: &str| {
        let args = on(did);
        let done = solarpds(&dir, &args.each_ref().map(String::as_str));
        (done.status.success(), text(&done))
    };

    // Taken, and what stands before it says that it was not, or nothing.
    for (seed, post) in [
        (10, Post::TakesAndSays(504)),
        (11, Post::TakesAndSays(400)),
        (12, Post::TakesAndHangsUp),
    ] {
        let account = old(&dir, &directory, seed, true, None);
        directory.inside().post = post;
        let (worked, said) = run(&account.did);
        assert!(worked, "{said}");
        assert!(is_on(&dir, &account.did));
        assert_eq!(directory.log(&account.did).len(), 2);
    }

    // Not taken: with a no it is sure, and without one it is not.
    for (seed, status, sure) in [(13, 400, true), (14, 429, true), (15, 503, false)] {
        let account = old(&dir, &directory, seed, true, None);
        directory.inside().post = Post::Only(status);
        let (worked, said) = run(&account.did);
        assert!(!worked, "{said}");
        assert_eq!(said.contains("Nothing was published"), sure, "{said}");
        assert_eq!(
            said.contains("the next run publishes that one"),
            sure,
            "{said}"
        );
        assert_eq!(
            said.contains("Whether it was taken is not known"),
            !sure,
            "{said}"
        );
        assert!(!is_on(&dir, &account.did));
        let kem = kem_of(&dir, &account.did).unwrap();
        assert!(run(&account.did).0);
        let mut published = directory
            .state(&account.did)
            .verification_methods
            .into_iter();
        assert!(published.any(|key| key == ("atproto_kem".to_owned(), kem.clone())));
        assert_eq!(kem_of(&dir, &account.did), Some(kem));
        assert_eq!(directory.log(&account.did).len(), 2);
        assert!(is_on(&dir, &account.did));
    }

    // Taken, and shown to nobody for a while.
    let account = old(&dir, &directory, 16, true, None);
    directory.inside().post = Post::TakesAndShowsTheOld;
    let (worked, said) = run(&account.did);
    assert!(!worked && said.contains("does not show it yet"), "{said}");
    assert!(!is_on(&dir, &account.did));
    directory.inside().shows = None;
    let posts = directory.inside().posts;
    let (.., seen) = stands(&dir, &account.did);
    let (worked, said) = run(&account.did);
    assert!(worked, "{said}");
    assert_eq!(directory.inside().posts, posts, "it was sent twice");
    assert!(is_on(&dir, &account.did));
    assert_eq!(events_after(&dir, seen), ["#identity"]);

    // Taken, and gone before it could be asked again.
    let account = old(&dir, &directory, 17, true, None);
    let gone = directory.clone();
    directory.inside().post = Post::Doing(Box::new(move || {
        gone.inside().get = Get::Only(502);
    }));
    let (worked, said) = run(&account.did);
    assert!(
        !worked && said.contains("could not be asked for it since"),
        "{said}"
    );
    directory.inside().get = Get::Usual;
    let posts = directory.inside().posts;
    assert!(run(&account.did).0);
    assert_eq!(directory.inside().posts, posts, "it was sent twice");
    assert!(is_on(&dir, &account.did));
}

/// The owner changes the DID with a key of their own at the very moment. Theirs
/// stands, and this comes after it.
#[test]
fn what_somebody_else_changed_meanwhile_is_not_undone() {
    let dir = TempDir::new("spaces-on-moved-on");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let mut state = directory.state(&alice.did);
    state.also_known_as = vec!["at://new.example.com".into()];
    let last = plc::cid(&directory.log(&alice.did)[0]).unwrap();
    let theirs = plc::sign(&state.operation(Some(&last)), &alice.recovery).unwrap();
    directory.inside().post = Post::SomebodyElseFirst(theirs.clone());
    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
    let said = refused(&dir, &on);
    assert!(said.contains("changed by somebody else"), "{said}");
    assert_eq!(directory.log(&alice.did)[1..], [theirs]);
    assert!(!is_on(&dir, &alice.did));

    fine(&dir, &on);
    let now = directory.state(&alice.did);
    assert_eq!(now.also_known_as, state.also_known_as);
    assert_eq!(directory.log(&alice.did).len(), 3);
    // The store takes the handle the DID has now.
    assert_eq!(
        stands(&dir, &alice.did).1.as_deref(),
        Some("new.example.com")
    );

    // Or they take the account elsewhere the moment after. The key is there,
    // and the account is not here any more.
    let bob = old(&dir, &directory, 4, true, None);
    let stood = stands(&dir, &bob.did).0;
    let genesis = directory.log(&bob.did)[0].clone();
    let (did, recovery) = (bob.did.clone(), key(4 ^ 0x80));
    directory.inside().post = Post::Then(Box::new(move |ours| {
        let state = plc::check_log(&did, &[genesis.clone(), ours.clone()]);
        let away = state
            .unwrap()
            .unwrap()
            .with_method("atproto", &key(77).public());
        plc::sign(&away.operation(plc::cid(ours).as_ref()), &recovery).unwrap()
    }));
    let on = ["spaces", "on", "s.db", &bob.did, "--plc", &directory.url];
    let said = refused(&dir, &on);
    assert!(said.contains("moved to another server"), "{said}");
    assert_eq!(directory.log(&bob.did).len(), 3);
    assert!(!is_on(&dir, &bob.did));
    assert_eq!(stands(&dir, &bob.did).0, stood);

    // What they change besides is kept as it then is, not as it was sent.
    let carol = old(&dir, &directory, 5, true, None);
    let genesis = directory.log(&carol.did)[0].clone();
    let (did, recovery) = (carol.did.clone(), key(5 ^ 0x80));
    directory.inside().post = Post::Then(Box::new(move |ours| {
        let state = plc::check_log(&did, &[genesis.clone(), ours.clone()]);
        let mut state = state.unwrap().unwrap();
        state.also_known_as = vec!["at://later.example.com".into()];
        plc::sign(&state.operation(plc::cid(ours).as_ref()), &recovery).unwrap()
    }));
    let on = ["spaces", "on", "s.db", &carol.did, "--plc", &directory.url];
    fine(&dir, &on);
    let (document, handle, ..) = stands(&dir, &carol.did);
    assert_eq!(handle.as_deref(), Some("later.example.com"));
    assert_eq!(
        Value::decode(&document.unwrap()).unwrap(),
        plc::document(&carol.did, &directory.state(&carol.did))
    );
}

/// An account that has moved away, or is still on its way in, is another
/// server's. So is one that has been ended.
#[test]
fn an_account_that_lives_elsewhere_is_left_alone() {
    let dir = TempDir::new("spaces-on-elsewhere");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let next = |state: &State, with: &SigningKey| {
        let last = plc::cid(directory.log(&alice.did).last().unwrap()).unwrap();
        plc::sign(&state.operation(Some(&last)), with).unwrap()
    };
    let state = directory
        .state(&alice.did)
        .with_method("atproto", &key(77).public());
    let op = next(&state, &alice.recovery);
    assert!(directory.inside().take(&alice.did, op));
    let stood = stands(&dir, &alice.did);
    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
    let said = refused(&dir, &on);
    assert!(said.contains(&key(77).public().to_did_key()), "{said}");
    assert!(
        said.contains(&alice.signing.public().to_did_key()),
        "{said}"
    );
    assert!(said.contains("moved to another server"), "{said}");
    assert_eq!(stands(&dir, &alice.did), stood);

    let last = plc::cid(directory.log(&alice.did).last().unwrap()).unwrap();
    let end = plc::sign(&plc::tombstone(&last), &alice.recovery).unwrap();
    assert!(directory.inside().take(&alice.did, end));
    let said = refused(&dir, &on);
    assert!(said.contains("ended by its owner"), "{said}");
    assert_eq!(stands(&dir, &alice.did), stood);
    assert_eq!(directory.inside().posts, 0);

    // One whose key was never brought here either, as after an import.
    let repo = common::Repo::build("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", 3, 1);
    std::fs::write(dir.file("repo.car"), repo.car()).unwrap();
    fine(&dir, &["import", "s.db", "repo.car"]);
    let said = refused(
        &dir,
        &[
            "spaces",
            "on",
            "s.db",
            "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa",
            "--plc",
            &directory.url,
        ],
    );
    assert!(said.contains("solarpds signing-key"), "{said}");
    let said = refused(
        &dir,
        &[
            "spaces",
            "on",
            "s.db",
            "did:plc:nobody",
            "--plc",
            &directory.url,
        ],
    );
    assert!(said.contains("no account did:plc:nobody"), "{said}");
}

/// A DID whose rotation keys are all its owner's is the owner's to change. They
/// are told what to publish, and once it is there this does the rest.
#[test]
fn an_owner_who_holds_the_keys_is_told_what_to_publish() {
    let dir = TempDir::new("spaces-on-owner");
    let directory = directory();
    let alice = old(&dir, &directory, 3, false, None);
    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
    let said = refused(&dir, &on);
    let kem = kem_of(&dir, &alice.did).unwrap();
    assert!(
        said.contains(&format!("\"atproto_kem\": \"{kem}\"")),
        "{said}"
    );
    assert!(
        said.contains(&alice.recovery.public().to_did_key()),
        "{said}"
    );
    assert!(said.contains("are not on yet"), "{said}");
    assert!(!is_on(&dir, &alice.did));
    // Asked again, it is the same key: the first may be on its way.
    assert!(refused(&dir, &on).contains(&kem));

    let key = solarpds_repo::PublicKey::from_did_key(&kem).unwrap();
    let state = directory.state(&alice.did).with_method("atproto_kem", &key);
    let last = plc::cid(&directory.log(&alice.did)[0]).unwrap();
    let op = plc::sign(&state.operation(Some(&last)), &alice.recovery).unwrap();
    assert!(directory.inside().take(&alice.did, op));
    let (.., seen) = stands(&dir, &alice.did);
    fine(&dir, &on);
    assert!(is_on(&dir, &alice.did));
    assert_eq!(events_after(&dir, seen), ["#identity"]);
    assert_eq!(directory.inside().posts, 0);
}

/// Of a `did:web` the document is a file on its owner's web server. What is
/// printed to put in it is good as it is.
#[test]
fn a_did_web_is_told_what_its_document_has_to_say() {
    let dir = TempDir::new("spaces-on-web");
    let did = "did:web:alice.example.com";
    let made = fine(&dir, &["create-account", "s.db", did]);
    let signing = made
        .lines()
        .find_map(|l| l.strip_prefix("signing key did:key:"))
        .unwrap();
    // No directory is asked: there is none at that address.
    let on = ["spaces", "on", "s.db", did, "--plc", "http://127.0.0.1:9"];
    let said = refused(&dir, &on);
    assert!(
        said.contains("https://alice.example.com/.well-known/did.json"),
        "{said}"
    );
    assert!(said.contains("solarpds identity s.db"), "{said}");
    let method = &said[said.find('{').unwrap()..=said.find('}').unwrap()];
    let document = |more: &str| {
        format!(
            r##"{{"id":"{did}","alsoKnownAs":["at://alice.example.com"],
                "verificationMethod":[{{"id":"{did}#atproto","type":"Multikey",
                  "controller":"{did}","publicKeyMultibase":"{signing}"}}{more}]}}"##
        )
    };
    std::fs::write(dir.file("without.json"), document("")).unwrap();
    let said = fine(&dir, &["identity", "s.db", "without.json"]);
    assert!(said.contains("its spaces are not on"), "{said}");
    assert!(said.contains("solarpds spaces on"), "{said}");
    assert!(!is_on(&dir, did));
    // The same key as before, now that there is a document.
    assert!(refused(&dir, &on).contains(method));

    let with = document(&format!(",{method}"));
    std::fs::write(dir.file("with.json"), &with).unwrap();
    let said = fine(&dir, &["identity", "s.db", "with.json"]);
    assert!(said.contains("its spaces are on"), "{said}");
    assert!(is_on(&dir, did));
    let read = solarpds_drisl::from_json(with.as_bytes()).unwrap();
    assert_eq!(
        document_key(&read, "#atproto_kem").map(|key| key.to_did_key()),
        kem_of(&dir, did)
    );
    let stood = stands(&dir, did);
    assert!(fine(&dir, &on).contains("nothing was changed"));
    assert_eq!(stands(&dir, did), stood);
}

/// While writes are closed nothing is made and nothing is sent. If they are
/// closed while the directory answers, or the disk is full by then, what was
/// published waits there, and is kept by the same command later.
#[test]
fn what_was_published_and_could_not_be_kept_is_kept_later() {
    let dir = TempDir::new("spaces-on-asleep");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
    let power = |state: PowerState| {
        store(&dir).set_power(state, None, now_micros()).unwrap();
    };
    let stood = stands(&dir, &alice.did);
    power(PowerState::Asleep);
    let said = refused(&dir, &on);
    assert!(said.contains("solarpds wake"), "{said}");
    assert_eq!(stands(&dir, &alice.did), stood);
    assert_eq!(directory.inside().gets, 0);
    power(PowerState::Awake);

    // A key that cannot be kept is not published.
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    let full = |on: &str| {
        conn.execute_batch(&format!(
            "CREATE TRIGGER full BEFORE {on} BEGIN SELECT RAISE(FAIL, 'the disk is full'); END"
        ))
        .unwrap();
    };
    let room = || conn.execute_batch("DROP TRIGGER full").unwrap();
    full("INSERT ON account_key");
    let said = refused(&dir, &on);
    assert!(
        said.contains("the disk is full") && said.contains("nothing was published"),
        "{said}"
    );
    assert_eq!(directory.inside().posts, 0);
    assert_eq!(stands(&dir, &alice.did), stood);
    room();

    // Nor is a document that cannot be kept lost.
    full("UPDATE OF did_doc ON account");
    let said = refused(&dir, &on);
    assert!(
        said.contains("the disk is full") && said.contains("Run this again"),
        "{said}"
    );
    assert_eq!(directory.log(&alice.did).len(), 2);
    assert!(!is_on(&dir, &alice.did));
    room();
    fine(&dir, &on);
    assert!(is_on(&dir, &alice.did));
    assert_eq!(directory.log(&alice.did).len(), 2);

    // The box is put to sleep while the directory takes its time.
    let bob = old(&dir, &directory, 4, true, None);
    let db = dir.file("s.db");
    directory.inside().post = Post::Doing(Box::new(move || {
        let store = solarpds_store::Store::open_existing(&db).unwrap();
        store
            .set_power(PowerState::Asleep, None, now_micros())
            .unwrap();
    }));
    let on = ["spaces", "on", "s.db", &bob.did, "--plc", &directory.url];
    let said = refused(&dir, &on);
    assert!(said.contains("Run this again"), "{said}");
    assert!(!is_on(&dir, &bob.did));
    power(PowerState::Awake);
    let posts = directory.inside().posts;
    fine(&dir, &on);
    assert!(is_on(&dir, &bob.did));
    assert_eq!(directory.inside().posts, posts, "it was sent twice");
}

/// The power goes at the moment the operation is on its way. It is taken, and
/// nobody is there to hear of it. The same command later finds it, and the key
/// is the one that was on the disk before it was sent.
#[test]
fn a_run_that_is_cut_off_while_it_sends_is_taken_up_by_the_next() {
    let dir = TempDir::new("spaces-on-killed");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let (.., seen) = stands(&dir, &alice.did);
    let running: Arc<Mutex<Option<Child>>> = Arc::default();
    let cut_off = running.clone();
    let (gone, wait) = std::sync::mpsc::channel();
    directory.inside().post = Post::Doing(Box::new(move || {
        let mut child = loop {
            let child = cut_off.lock().unwrap().take();
            if let Some(child) = child {
                break child;
            }
            std::thread::yield_now();
        };
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        gone.send(()).unwrap();
    }));
    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
    let child = program()
        .current_dir(&dir.0)
        .args(on)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    *running.lock().unwrap() = Some(child);
    wait.recv().unwrap();
    while directory.log(&alice.did).len() < 2 {
        std::thread::yield_now();
    }
    assert!(!is_on(&dir, &alice.did));
    let kem = kem_of(&dir, &alice.did).unwrap();
    fine(&dir, &on);
    assert!(is_on(&dir, &alice.did));
    assert_eq!(kem_of(&dir, &alice.did), Some(kem));
    assert_eq!(directory.inside().posts, 1);
    assert_eq!(events_after(&dir, seen), ["#identity"]);
}

/// Two at once: each has read the directory before the other sends anything.
/// Both end with the spaces on, by one operation and with one key.
#[test]
fn two_at_the_same_moment_make_one_key_and_one_operation() {
    let dir = TempDir::new("spaces-on-two");
    let directory = directory();
    for seed in 20..24 {
        let account = old(&dir, &directory, seed, true, None);
        directory.inside().meet = Some(Arc::new(Barrier::new(2)));
        let start = || {
            program()
                .current_dir(&dir.0)
                .args([
                    "spaces",
                    "on",
                    "s.db",
                    &account.did,
                    "--plc",
                    &directory.url,
                ])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        };
        let both = [start(), start()];
        for one in both {
            let done = one.wait_with_output().unwrap();
            assert!(done.status.success(), "{}", text(&done));
        }
        directory.inside().meet = None;
        assert_eq!(directory.log(&account.did).len(), 2);
        assert!(is_on(&dir, &account.did));
    }
}

/// Another account here has the handle that the DID has now. It is said before
/// anything is published, not after.
#[test]
fn a_handle_that_another_account_has_stops_it_before_anything_is_published() {
    let dir = TempDir::new("spaces-on-handle");
    let directory = directory();
    let alice = old(&dir, &directory, 3, true, None);
    let mut state = directory.state(&alice.did);
    let bob = old(&dir, &directory, 4, true, None);
    state.also_known_as = vec!["at://a4.example.com".into()];
    let last = plc::cid(&directory.log(&alice.did)[0]).unwrap();
    let op = plc::sign(&state.operation(Some(&last)), &alice.recovery).unwrap();
    assert!(directory.inside().take(&alice.did, op));
    let stood = stands(&dir, &alice.did);
    let on = ["spaces", "on", "s.db", &alice.did, "--plc", &directory.url];
    let said = refused(&dir, &on);
    assert!(said.contains("another account here"), "{said}");
    assert_eq!(directory.inside().posts, 0);
    assert_eq!(stands(&dir, &alice.did), stood);

    // Published by the owner all the same, it waits until the handle is free.
    let secret = SigningKey::from_bytes(Curve::P256, &[5; 32]).unwrap();
    {
        let store = store(&dir);
        let account = the(&store, &alice.did);
        store.set_kem_key(&account, &secret.to_bytes()).unwrap();
    }
    let state = state.with_method("atproto_kem", &secret.public());
    let last = plc::cid(directory.log(&alice.did).last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&last)), &alice.recovery).unwrap();
    assert!(directory.inside().take(&alice.did, op));
    let said = refused(&dir, &on);
    assert!(said.contains("once that is settled"), "{said}");
    assert!(!is_on(&dir, &alice.did));
    {
        let store = store(&dir);
        let document = store.did_doc(&the(&store, &bob.did)).unwrap().unwrap();
        store
            .set_identity(&bob.did, Some("free.example.com"), &document, now_micros())
            .unwrap();
    }
    fine(&dir, &on);
    assert!(is_on(&dir, &alice.did));
    assert_eq!(directory.inside().posts, 0);
}

/// A handle that the owner chose here among several the DID has stays, and so
/// does one that the DID does not give at all if it gives none.
#[test]
fn the_handle_chosen_here_stays_if_the_did_has_it() {
    let dir = TempDir::new("spaces-on-names");
    let directory = directory();
    for (seed, names, had, keeps) in [
        (
            3,
            &["at://one.example.com", "at://two.example.com"][..],
            "two.example.com",
            "two.example.com",
        ),
        (
            4,
            &["https://example.com"],
            "own.example.com",
            "own.example.com",
        ),
        (
            5,
            &["at://it.example.com"],
            "old.example.com",
            "it.example.com",
        ),
    ] {
        let Old { did, recovery, .. } = old(&dir, &directory, seed, true, None);
        let mut state = directory.state(&did);
        state.also_known_as = names.iter().map(|name| (*name).to_owned()).collect();
        let last = plc::cid(&directory.log(&did)[0]).unwrap();
        let op = plc::sign(&state.operation(Some(&last)), &recovery).unwrap();
        assert!(directory.inside().take(&did, op));
        {
            let store = store(&dir);
            let document = store.did_doc(&the(&store, &did)).unwrap().unwrap();
            store
                .set_identity(&did, Some(had), &document, now_micros())
                .unwrap();
        }
        fine(
            &dir,
            &["spaces", "on", "s.db", &did, "--plc", &directory.url],
        );
        assert_eq!(stands(&dir, &did).1.as_deref(), Some(keeps));
        assert_eq!(directory.state(&did).also_known_as, state.also_known_as);
    }
}
