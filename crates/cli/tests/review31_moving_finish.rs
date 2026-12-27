//! What the program says at the end of a run of `move-in` or `move-out`, held
//! against what comes of doing what it says.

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

use mover::*;
use review31_moving::Scene;
use serde_json::Value as Json;
use solarpds_repo::{Curve, SigningKey};
use solarpds_testkit::run;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The line a first run ends with, for the second.
fn second_run(said: &str) -> String {
    let mut lines = said.lines().map(str::trim_start);
    let line = lines.find(|line| line.starts_with("solarpds move-in"));
    line.expect("no command is given").to_owned()
}

/// What a server says that is ill.
fn ill() -> Reply {
    Reply::error(500, "InternalServerError", "Internal Server Error")
}

#[test]
fn the_second_run_as_it_is_printed_names_the_recovery_key_of_the_first() {
    let scene = Scene::coming("recovery");
    let key = SigningKey::from_bytes(Curve::K256, &[0x44; 32]).unwrap();
    let key = key.public().to_did_key();
    let said = scene.run(scene.in_args(), &["--recovery-key", &key]).done();
    // What is printed is run as it is, with the two gaps filled.
    let line = second_run(&said)
        .replace("--password -", "--password the-password")
        .replace("<code>", "12345-ABCDE");
    let args: Vec<&str> = line.split_whitespace().skip(1).collect();
    scene.run(args, &[]).done();
    let keys = scene.directory.state(&scene.did).rotation_keys;
    assert!(
        keys.contains(&key),
        "the operation is made for good, without the recovery key: {keys:?}"
    );
}

#[test]
fn the_second_run_as_it_is_printed_has_all_that_the_first_was_told() {
    let scene = Scene::coming("carried");
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[], false);
    write(&there, &scene.did, &far, "one", "hello", &[]);
    drop(there);
    // A store whose path a shell would take apart, and break off in.
    let folder = scene.dir.file("my mother's $box");
    std::fs::create_dir(&folder).unwrap();
    let store = "my mother's $box/here.db";
    let mut args = scene.in_args();
    args[1] = store;
    let more = ["--leave-missing-blobs", "--leave-space", &far];
    let said = scene.run(args.clone(), &more).done();
    let line = second_run(&said);
    for words in [
        &format!("--plc {}", scene.directory.url),
        "--leave-missing-blobs",
        &format!("--leave-space {far}"),
    ] {
        says(&line, words);
    }
    assert!(!said.contains("the-password"), "{said}");
    // It is run by a shell, as it is but for the two gaps.
    let line = line.replace("<code>", "12345-ABCDE").replacen(
        "solarpds",
        &run::typed(env!("CARGO_BIN_EXE_solarpds")),
        1,
    );
    let line = format!("echo the-password | {line}");
    let ran = std::process::Command::new("sh")
        .args(["-c", &line])
        .current_dir(&scene.dir.0)
        .output()
        .unwrap();
    let ran = Ran::of(&ran).done();
    says(&ran, &format!("{far} is left at"));
    let here = solarpds_store::Store::open_existing(&folder.join("here.db")).unwrap();
    assert_eq!(active(&here, &scene.did), Some(true));
    assert_eq!(notes(&here, &scene.did, &far), [""; 0]);
}

#[test]
fn a_rotation_key_that_will_be_dropped_is_named_before_the_code_is_used() {
    let scene = Scene::coming("dropped");
    let keys = scene.directory.state(&scene.did).rotation_keys;
    assert_eq!(keys.len(), 1);
    let said = scene.copy().done();
    let at = |words: &str| {
        said.find(words)
            .unwrap_or_else(|| panic!("no {words}: {said}"))
    };
    assert!(at(&keys[0]) < at("solarpds move-in"), "{said}");
    says(&said, "with --recovery-key when you finish");
    // Given again, it is kept, and there is nothing to say.
    let flags = ["--recovery-key", &keys[0]];
    let said = scene.run(scene.in_args(), &flags).done();
    assert!(!said.contains("keeps none of these"), "{said}");
}

#[test]
fn an_account_that_a_run_leaves_deactivated_is_said_to_be_so() {
    let scene = Scene::going("still-off");
    // As a run leaves it that was killed. Its own words may be long gone.
    scene.here().deactivate(&scene.did, now()).unwrap();
    scene
        .other
        .twist(|req| (req.nsid == "com.atproto.repo.importRepo").then(ill));
    let ran = scene.leave(&[]);
    assert!(!ran.ok);
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    assert!(
        ran.said.contains("solarpds activate"),
        "it takes no writes, and all that is said is: {}",
        ran.said
    );
}

#[test]
fn an_account_that_is_deactivated_is_not_said_to_be_as_it_was() {
    let scene = Scene::going("as-it-was");
    found(&scene.here(), &scene.did, &scene.own(), &[], true);
    scene.here().deactivate(&scene.did, now()).unwrap();
    scene
        .other
        .before_spaces(&Reply::error(501, "MethodNotImplemented", ""));
    let ran = scene.leave(&[]);
    assert!(!ran.ok);
    assert!(
        ran.said.contains("solarpds activate"),
        "it takes no writes, and all that is said is: {}",
        ran.said
    );
}

#[test]
fn a_move_to_a_server_that_goes_by_another_address_is_finished_as_is_said() {
    // One that answers at one address for many, and names the one that the
    // account is to be found at.
    let scene = Scene::going("address");
    found(&scene.here(), &scene.did, &scene.own(), &[], true);
    let is_ill = Arc::new(AtomicBool::new(true));
    let (other, so) = (scene.other.clone(), is_ill.clone());
    scene.other.twist(move |req| match req.nsid.as_str() {
        "com.atproto.identity.getRecommendedDidCredentials" => {
            let mut reply = other.answer(req);
            let mut says: Json = serde_json::from_slice(&reply.body).unwrap();
            says["services"]["atproto_pds"]["endpoint"] = "https://one-of-many.other.test".into();
            reply.body = says.to_string().into_bytes();
            Some(reply)
        }
        "com.atproto.server.activateAccount" => so.load(Ordering::SeqCst).then(ill),
        _ => None,
    });
    let named = "--address-in-did https://one-of-many.other.test";
    scene.leave(&[]).stopped(&[named]);
    assert!(active(&scene.here(), &scene.did) == Some(true));
    let named: Vec<&str> = named.split(' ').collect();
    scene
        .leave(&named)
        .stopped(&["is not active yet", "run this same command again"]);
    is_ill.store(false, Ordering::SeqCst);
    let ran = scene.leave(&named);
    says(
        &ran.said,
        &format!("https://one-of-many.other.test (at {})", scene.other.url),
    );
    assert!(
        ran.ok,
        "active at neither server, and the same command run again says: {}",
        ran.said
    );
}

#[test]
fn a_move_whose_old_server_will_not_let_go_is_said_to_be_done() {
    let scene = Scene::coming("let-go");
    scene.copy().done();
    scene
        .other
        .twist(|req| (req.nsid == "com.atproto.server.deactivateAccount").then(ill));
    let ran = scene.finish();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
    let code = "com.atproto.identity.signPlcOperation";
    assert_eq!(scene.other.asked(code), 1);
    scene.other.straight();
    // An app writes here at once.
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "new", "here", &[]);
    let again = scene.finish();
    assert!(
        ran.said.contains("has moved here") || again.said.contains("has moved here"),
        "it has moved, and is active at the old server too. What is said is first:\n{}\nand \
         then:\n{}",
        ran.said,
        again.said
    );
    // It is done, and what is left is; it was not twice, as the account is in
    // use here, and nothing was copied over what was written here.
    let said = ran.stopped(&["Internal Server Error", "Run this same command again"]);
    says(&said, "and it is active here");
    says(&again.done(), "it is deactivated at");
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(active(&scene.other.store(), &scene.did), Some(false));
    assert_eq!(scene.other.asked(code), 0);
    assert!(notes(&scene.here(), &scene.did, &far).contains(&"new".to_owned()));
    // Once more does no harm.
    scene.finish().done();
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
}

#[test]
fn a_server_is_not_asked_to_deactivate_what_has_just_come_to_it() {
    // Whoever runs it once more gives this server's own address, by which it is
    // the account here that would be deactivated.
    let scene = Scene::coming("itself");
    let deactivate = "com.atproto.server.deactivateAccount";
    scene.copy().done();
    scene
        .other
        .twist(move |req| (req.nsid == deactivate).then(ill));
    assert!(!scene.finish().ok);
    scene.other.asked(deactivate);
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.server.describeServer").then(|| {
            Reply::json(&serde_json::json!({
                "did": "did:web:here.test", "availableUserDomains": [],
            }))
        })
    });
    scene.finish().stopped(&["is this server itself"]);
    assert_eq!(scene.other.asked(deactivate), 0);
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    // One that does not say who it is, is not asked either.
    scene
        .other
        .twist(|req| (req.nsid == "com.atproto.server.describeServer").then(ill));
    scene.finish().stopped(&["Run this same command again"]);
    assert_eq!(scene.other.asked(deactivate), 0);
}

#[test]
fn an_account_that_is_active_here_by_mistake_is_not_deactivated_elsewhere() {
    // It is active here, and the directory names the other server: nothing is
    // deactivated there.
    let scene = Scene::coming("not-named");
    scene.copy().done();
    active_all_the_same(&scene.here(), &scene.did);
    scene.finish().stopped(&["is already here, and active"]);
    assert_eq!(scene.other.asked("com.atproto.server.deactivateAccount"), 0);
    assert_eq!(active(&scene.other.store(), &scene.did), Some(true));
}
