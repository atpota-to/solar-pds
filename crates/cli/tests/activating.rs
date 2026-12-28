//! `activate`, which asks the directory first: an account takes writes here only if its DID
//! says that it is here, and its owner hears what is not as it should be. And `announce`,
//! which tells relays of one that is active once more, if they would believe it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod machine;

use machine::{Asked, How, Scene, did_key, key, now, says, stolen};
use solarpds_drisl::Value;
use solarpds_repo::plc::State;
use solarpds_repo::{CarReader, Commit};
use solarpds_store::Served;

const HOST: &str = "here.test";

/// An account here that was made inactive, with the owner's key 1 above the server's.
fn stopped(name: &str) -> (Scene, String) {
    let scene = Scene::new(name);
    let did = scene.account("here.db", "ann.example.com", HOST, &[1]);
    scene.plain(&["deactivate", "here.db", &did], "").done();
    assert!(!scene.has("here.db", &did).1);
    (scene, did)
}

#[test]
fn an_account_is_active_again_with_the_handle_that_its_did_has_now() {
    let (scene, did) = stopped("again");
    let renamed = |state: &mut State| {
        state.also_known_as = vec!["at://new.example.com".to_owned()];
    };
    scene.change(&did, &key(1), None, renamed).unwrap();
    let said = scene.run(&["activate", "here.db", &did]).done();
    says(&said, "is active, and its DID names https://here.test");
    says(
        &said,
        &format!("SEE TO THIS: whoever has {} can take", did_key(1)),
    );
    assert!(
        !said.contains("the key that this server has for its spaces"),
        "{said}"
    );
    let (account, is_active) = scene.has("here.db", &did);
    assert!(is_active);
    assert_eq!(account.handle.as_deref(), Some("new.example.com"));
    // Once more is fine.
    scene.run(&["activate", "here.db", &did]).done();
}

/// What relays have been told so far: what each event is, and what it says.
fn told(scene: &Scene) -> Vec<(String, Value)> {
    let events = scene.store("here.db").events_after(0, 1000).unwrap();
    let read = |(_, frame): &(i64, Vec<u8>)| {
        // The header is a few bytes long, and what follows it is the event.
        let ends = |at: &usize| Value::decode(&frame[..*at]).is_ok();
        let (header, event) = frame.split_at((1..64).find(ends).unwrap());
        let Value::Text(kind) = Value::decode(header).unwrap().get("t").unwrap().clone() else {
            panic!("{header:?}")
        };
        (kind, Value::decode(event).unwrap())
    };
    events.iter().map(read).collect()
}

/// A handle that was changed by other means: relays have the old one, and so has the store.
#[test]
fn relays_are_told_again_of_an_account_with_the_handle_that_its_did_has_now() {
    let scene = Scene::new("announce");
    let did = scene.account("here.db", "ann.example.com", HOST, &[1]);
    let renamed = |state: &mut State| {
        state.also_known_as = vec!["at://new.example.com".to_owned()];
    };
    scene.change(&did, &key(1), None, renamed).unwrap();
    let (before, _) = scene.has("here.db", &did);
    let announce = ["announce", "here.db", &did];
    // That the store has the new one is told by itself. After that it is the same each time.
    for more in [4, 3] {
        let events = told(&scene).len();
        let said = scene.run(&announce).done();
        says(&said, "its handle, which is new.example.com by its DID");
        says(&said, "request-crawl <relay> --hostname here.test`");
        assert!(!said.contains("SEE TO THIS"), "{said}");
        let (account, is_active) = scene.has("here.db", &did);
        assert!(is_active);
        assert_eq!(account.handle.as_deref(), Some("new.example.com"));
        // Nothing was written to the repo for it.
        assert_eq!(account.commit, before.commit);
        let all = told(&scene);
        assert_eq!(all.len(), events + more);
        let [active, identity, sync] = &all[all.len() - 3..] else {
            panic!("{all:?}")
        };
        let text = |text: &str| Some(Value::Text(text.to_owned()));
        assert_eq!(active.0, "#account");
        assert_eq!(active.1.get("active"), Some(&Value::Bool(true)));
        assert_eq!(identity.0, "#identity");
        assert_eq!(identity.1.get("handle"), text("new.example.com").as_ref());
        assert_eq!(sync.0, "#sync");
        assert_eq!(sync.1.get("rev"), text(&account.rev.to_string()).as_ref());
        for (_, said) in [active, identity, sync] {
            assert_eq!(said.get("did"), text(&did).as_ref());
        }
    }
    // Relays do not ask whose keys the DID can be changed with.
    let without = |state: &mut State| state.rotation_keys = vec![did_key(1)];
    scene.change(&did, &key(1), None, without).unwrap();
    scene.run(&announce).done();
    // A handle that another account here has is not taken over, and that is said.
    let bob = scene.account("here.db", "bob.example.com", HOST, &[1]);
    let as_bob = |state: &mut State| {
        state.also_known_as = vec!["at://bob.example.com".to_owned()];
    };
    scene.change(&did, &key(1), None, as_bob).unwrap();
    let said = scene.run(&announce).done();
    says(&said, "SEE TO THIS");
    says(&said, &bob);
}

/// The store goes on by the handle that it has where the DID gives none. Nobody else does,
/// and the owner must not take it that all is well.
#[test]
fn a_did_without_a_handle_is_told_of_and_its_owner_hears_that_nobody_sees_one() {
    let scene = Scene::new("announce-no-handle");
    let did = scene.account("here.db", "ann.example.com", HOST, &[1]);
    for names in [vec![], vec!["at://not_a_handle".to_owned()]] {
        let without = |state: &mut State| state.also_known_as = names;
        scene.change(&did, &key(1), None, without).unwrap();
        let said = scene.run(&["announce", "here.db", &did]).done();
        says(&said, "its handle, which is none by its DID");
        says(&said, "SEE TO THIS");
        says(&said, "names no handle that can be used");
        let (account, _) = scene.has("here.db", &did);
        assert_eq!(account.handle.as_deref(), Some("ann.example.com"));
    }
    // What it says to do gives it one.
    let command = format!("solarpds plc change here.db {did} --handle ann.example.com");
    let words: Vec<&str> = command.split(' ').skip(1).collect();
    scene.run_saying(&words, "yes\n").done();
    let said = scene.run(&["announce", "here.db", &did]).done();
    says(&said, "its handle, which is ann.example.com by its DID");
    assert!(!said.contains("SEE TO THIS"), "{said}");
}

/// An account that was brought as a file and given a key of its own is active, and its newest
/// commit is still as the other server signed it. No relay would believe that one.
#[test]
fn what_relays_are_told_again_is_signed_with_the_key_that_the_did_has() {
    let scene = Scene::new("announce-signs");
    let did = scene.account("there.db", "ann.example.com", "there.test", &[1]);
    let export = ["export", "there.db", &did, "ann.car"];
    scene.plain(&export, "").done();
    scene.plain(&["import", "here.db", "ann.car"], "").done();
    let mine = scene.key_file(7);
    let give = ["signing-key", "here.db", &did, &mine];
    scene.plain(&give, "").done();
    let here = |state: &mut State| {
        *state = State::new(
            vec![did_key(1)],
            &key(7).public(),
            "ann.example.com",
            "https://here.test",
        );
    };
    scene.change(&did, &key(1), None, here).unwrap();
    let (before, is_active) = scene.has("here.db", &did);
    assert!(is_active);
    scene.run(&["announce", "here.db", &did]).done();
    let (account, _) = scene.has("here.db", &did);
    assert!(account.rev > before.rev && account.data == before.data);
    let all = told(&scene);
    let (kind, sync) = all.last().unwrap();
    assert_eq!(kind, "#sync");
    let Some(Value::Bytes(car)) = sync.get("blocks") else {
        panic!("{sync:?}")
    };
    let mut car = CarReader::new(car.as_slice()).unwrap();
    let (cid, commit) = car.next().unwrap().unwrap();
    assert_eq!(cid, account.commit);
    let commit = Commit::decode(commit).unwrap();
    commit.verify(&key(7).public()).unwrap();
}

/// Relays go by the DID. What they would not believe is not told, and what is wrong is said.
#[test]
fn nothing_is_told_of_an_account_that_relays_would_not_look_for_here() {
    let scene = Scene::new("announce-refused");
    let did = scene.account("here.db", "ann.example.com", HOST, &[1]);
    let announce = ["announce", "here.db", &did];
    let refused = |saying: &[&str]| {
        let events = told(&scene);
        let said = scene.run(&announce).stopped(saying);
        says(&said, "relays were told nothing");
        assert_eq!(told(&scene), events);
    };

    scene.twist(|_, _: &Asked| How::HangsUp);
    refused(&[]);
    scene.straight();

    // A DID that names no server at all, also where none has run on the store yet.
    let had = scene.directory.state(&did).services;
    let nowhere = |state: &mut State| state.services.clear();
    scene.change(&did, &key(1), None, nowhere).unwrap();
    let change = format!("solarpds plc change here.db {did} --hostname <name>");
    refused(&["names no server", &change]);
    let there = |state: &mut State| state.services = had.clone();
    scene.change(&did, &key(1), None, there).unwrap();

    // The server here goes by another name than the DID has.
    let serve_as = |address: &str| {
        let served = Served {
            address: address.to_owned(),
            directory: scene.directory.url.clone(),
        };
        scene.store("here.db").serve_as(&served).unwrap();
    };
    serve_as("https://other.test");
    refused(&[
        "names https://here.test as its server",
        "goes by https://other.test",
        &change,
    ]);
    serve_as("https://here.test");
    scene.run(&announce).done();
    scene.change(&did, &key(1), None, nowhere).unwrap();
    refused(&["names no server", &change]);
    // The same address may be written in another way.
    let otherwise = |state: &mut State| {
        state.services = had.clone();
        state.services[0].1.endpoint = "https://HERE.test/".to_owned();
    };
    scene.change(&did, &key(1), None, otherwise).unwrap();
    let said = scene.run(&announce).done();
    says(&said, "request-crawl <relay> --hostname here.test`");

    // What is on its way may say something else in a moment.
    scene.twist(|_, asked: &Asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    let change = [
        "plc", "change", "here.db", &did, "--handle", "b.test", "--yes",
    ];
    scene.run(&change).stopped(&["The same command goes on"]);
    scene.straight();
    refused(&["on its way", "solarpds plc change"]);
    // Once it is there after all, there is nothing more to run than this.
    let before = scene.store("here.db").before(&did).unwrap();
    let op = Value::decode(before.operation.unwrap().signed.bytes()).unwrap();
    scene.directory.take(&did, &op);
    let said = scene.run(&announce).done();
    says(&said, "has landed");
    says(&said, "its handle, which is b.test by its DID");

    // Asleep it tells nobody anything.
    let sleeps = ["wind-down", "here.db"];
    scene.plain(&sleeps, "").done();
    let events = told(&scene).len();
    scene
        .run(&announce)
        .stopped(&["writes are closed", "solarpds wake here.db"]);
    assert_eq!(told(&scene).len(), events);
    scene.plain(&["wake", "here.db"], "").done();

    scene.plain(&["deactivate", "here.db", &did], "").done();
    refused(&[
        "is not active here",
        &format!("solarpds activate here.db {did}"),
    ]);
    assert!(!scene.has("here.db", &did).1);
    scene.run(&["activate", "here.db", &did]).done();

    scene.change(&did, &key(1), None, stolen).unwrap();
    refused(&[
        "names https://thief.test as its server",
        "solarpds recover here.db",
    ]);
}

#[test]
fn an_account_whose_did_names_another_key_stays_as_it_is() {
    let (scene, did) = stopped("elsewhere");
    scene.change(&did, &key(1), None, stolen).unwrap();
    let activate = ["activate", "here.db", &did];
    scene.run(&activate).stopped(&[
        "names https://thief.test as its server",
        "solarpds recover here.db",
    ]);
    assert!(!scene.has("here.db", &did).1);
    // The store knows it now, and goes by that also where nobody is asked.
    scene
        .plain(&["activate", "here.db", &did, "--without-asking"], "")
        .stopped(&["another signing key"]);
    assert!(!scene.has("here.db", &did).1);
}

#[test]
fn an_account_whose_did_was_ended_or_has_no_key_of_the_servers_stays_as_it_is() {
    let (scene, did) = stopped("ended");
    let without = |state: &mut State| state.rotation_keys = vec![did_key(1)];
    scene.change(&did, &key(1), None, without).unwrap();
    let activate = ["activate", "here.db", &did];
    let said = scene.run(&activate).stopped(&[
        "lists none of this server's rotation keys",
        "--key <key-file> --recovery-key <the same key>",
        &did_key(1),
    ]);
    // What it says to do does it.
    says(&said, "solarpds plc change here.db");
    let mine = scene.key_file(1);
    let change = [
        "plc",
        "change",
        "here.db",
        &did,
        "--key",
        &mine,
        "--recovery-key",
        &did_key(1),
    ];
    // Somebody has changed the keys, and that is not looked past unasked.
    scene.run_saying(&change, "yes\n").done();
    scene.run(&activate).done();
    assert!(scene.has("here.db", &did).1);

    scene.plain(&["deactivate", "here.db", &did], "").done();
    scene.end(&did, &key(1));
    scene
        .run(&activate)
        .stopped(&["has been ended", "solarpds recover"]);
}

/// Without a network the store's own knowledge has to do, and that is said.
#[test]
fn a_directory_that_does_not_answer_changes_nothing() {
    let (scene, did) = stopped("silent");
    scene.twist(|_, _: &Asked| How::HangsUp);
    scene
        .run(&["activate", "here.db", &did])
        .stopped(&["Nothing was changed", "--without-asking"]);
    assert!(!scene.has("here.db", &did).1);
    let without = ["activate", "here.db", &did, "--without-asking"];
    says(&scene.plain(&without, "").done(), "is active");
    assert!(scene.has("here.db", &did).1);
}

/// An account that is taken on, and whose repo nobody brought, is not to go before the world
/// with an empty one.
#[test]
fn an_account_without_a_repo_is_not_active() {
    let scene = Scene::new("bare");
    let did = scene.account("there.db", "ann.example.com", "there.test", &[1]);
    let let_in = ["let-in", "here.db", &did, "--hostname", HOST];
    scene.run(&let_in).done();
    let store = scene.store("here.db");
    let account = store.account(&did).unwrap();
    if account.is_none() {
        // It is made when somebody signs in at the door.
        let settling = solarpds_server::identity::Settling {
            place: solarpds_server::identity::Place::Store(&store),
            directory: &scene.directory.url,
            read: &|_| Err("nothing".to_owned()),
            now: &now,
            say: &|_| {},
            pause: &|_| {},
            until: None,
            answers: None,
        };
        let seen = settling.seen(&did).unwrap();
        store
            .account_arrives(&seen.before, &seen.seen, now())
            .unwrap();
    }
    let account = store.account(&did).unwrap().unwrap();
    let signing = store.signing_key_public(&account).unwrap().unwrap();
    drop(store);
    let ours = scene.store_key("here.db").public().to_did_key();
    let here = |state: &mut State| {
        *state = State::new(
            vec![did_key(1), ours],
            &signing,
            "ann.example.com",
            "https://here.test",
        );
    };
    scene.change(&did, &key(1), None, here).unwrap();
    let activate = ["activate", "here.db", &did];
    scene
        .run(&activate)
        .stopped(&["no repo has come for", "--repo <file.car>", "--empty-repo"]);
    // What it says to do does it, and nothing is sent for that.
    scene
        .plain(&["export", "there.db", &did, "ann.car"], "")
        .done();
    let recover = [
        "recover",
        "here.db",
        &did,
        "--hostname",
        HOST,
        "--repo",
        "ann.car",
        "--recovery-key",
        &did_key(2),
    ];
    let said = scene.run(&recover).done();
    says(&said, "more recovery keys are for `solarpds plc change`");
    assert!(scene.has("here.db", &did).1);
    assert_eq!(scene.operations(&did), 2);
}

/// A key for spaces that is another server's: the account is active, its spaces cannot be
/// checked, and what mends it is said.
#[test]
fn a_wrong_key_for_spaces_and_a_handle_of_anothers_are_told() {
    let (scene, did) = stopped("spaces");
    let bob = scene.account("here.db", "bob.example.com", HOST, &[1]);
    let wrong = |state: &mut State| {
        *state = state.clone().with_method("atproto_kem", &key(5).public());
        state.also_known_as = vec!["at://bob.example.com".to_owned()];
    };
    scene.change(&did, &key(1), None, wrong).unwrap();
    let said = scene.run(&["activate", "here.db", &did]).done();
    says(&said, "the key that this server has for its spaces");
    says(&said, "has no handle here");
    says(&said, &bob);
    says(&said, &format!("solarpds spaces on here.db {did}"));
    scene.run(&["spaces", "on", "here.db", &did]).done();
    let said = scene.run(&["activate", "here.db", &did]).done();
    assert!(
        !said.contains("the key that this server has for its spaces"),
        "{said}"
    );
    assert!(scene.has("here.db", &did).1);
}

/// An operation that brings the account here was cut off. Whoever goes on with `activate`
/// has the same operation sent, and not another.
#[test]
fn an_operation_that_brings_the_account_here_is_gone_on_with() {
    let (scene, did) = stopped("way");
    let copied = scene.store_key("here.db");
    scene.change(&did, &copied, None, stolen).unwrap();
    let mine = scene.key_file(1);
    scene.twist(|_, asked: &Asked| match asked.is_post() {
        true => How::HangsUp,
        false => How::Usual,
    });
    let recover = [
        "recover",
        "here.db",
        &did,
        "--hostname",
        HOST,
        "--key",
        &mine,
    ];
    let activate = ["activate", "here.db", &did];
    scene.run(&recover).stopped(&["The same command goes on"]);
    let is_named = |of: &Scene| of.directory.state(&did).pds() == Some("https://here.test");
    scene.run(&activate).stopped(&["is as it was"]);
    assert!(!is_named(&scene) && !scene.has("here.db", &did).1);
    scene.straight();
    let said = scene.run(&activate).done();
    says(&said, "the operation of `solarpds recover`");
    says(&said, "is active");
    assert!(is_named(&scene) && scene.has("here.db", &did).1);
}
