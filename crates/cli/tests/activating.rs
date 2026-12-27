//! `activate`, which asks the directory first: an account takes writes here only if its DID
//! says that it is here, and its owner hears what is not as it should be.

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
use solarpds_repo::plc::State;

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
