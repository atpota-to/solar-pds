//! Whom the second run of `move-in` takes for the one who is asking, where the old server
//! does not let anybody in.
//!
//! A name in the PLC directory is whatever its owner had put there, and nobody checks that
//! it is a name: it can be the e-mail address that somebody signs in by. An account that has
//! moved away from here, or whose server is gone, keeps the name that it had last.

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
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};

const ADDRESS: &str = "mover@example.com";

/// A rotation key that somebody keeps for themselves.
fn own() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap()
}

/// Has the directory say this of the one who stays.
fn publish(scene: &Scene, state: &plc::State, key: &SigningKey) {
    let log = scene.directory.log(&scene.stays);
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), key).unwrap();
    scene.directory.take(&scene.stays, op);
    plc::check_log(&scene.stays, &scene.directory.log(&scene.stays)).unwrap();
}

/// The one who stays is deactivated here by whoever runs this server, has a rotation key of
/// their own, and has the directory say that they go by this.
fn deactivated_and_called(scene: &Scene, name: &str) {
    pasted(
        &scene.dir,
        &format!("solarpds deactivate here.db {}", scene.stays),
    )
    .done();
    let ours = scene.here().plc_rotation_key().unwrap();
    let mut state = scene.directory.state(&scene.stays);
    state.rotation_keys.insert(0, own().public().to_did_key());
    publish(scene, &state, &ours);
    state.also_known_as = vec![format!("at://{name}")];
    publish(scene, &state, &own());
}

/// Has the old server take the e-mail address of the one who moves, as real ones do.
fn knows_the_address(scene: &Scene) {
    let did = scene.did.clone();
    scene.other.twist(move |req| {
        let signs_in = req.nsid == "com.atproto.server.createSession"
            && String::from_utf8_lossy(&req.body).contains(ADDRESS);
        signs_in.then(|| {
            Reply::json(&serde_json::json!({
                "did": did, "handle": "mover.test", "accessJwt": did, "refreshJwt": "refresh",
            }))
        })
    });
}

fn silent(scene: &Scene) {
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
}

/// The first run of the newcomer, who signs in by an e-mail address, and the command that
/// it prints.
fn copied_by_address(scene: &Scene) -> String {
    knows_the_address(scene);
    let mut args = scene.in_args();
    args[5] = ADDRESS;
    let said = scene.run(args, &[]).done();
    printed(&said, "solarpds move-in")
}

/// Somebody whom the owner of this server has turned off has put the newcomer's e-mail
/// address into the directory, and the old server is silent when the newcomer runs the
/// second command as it was printed.
#[test]
fn an_address_in_the_directory_lets_nobody_else_back_in() {
    let scene = Scene::coming("r38-address");
    deactivated_and_called(&scene, ADDRESS);
    let line = copied_by_address(&scene);
    silent(&scene);
    let said = pasted(&scene.dir, &line).stopped(&["502"]);
    assert_eq!(
        active(&scene.here(), &scene.stays),
        Some(false),
        "the newcomer, {}, ran this:\n{line}\nand was told this:\n{said}",
        scene.did
    );
}

/// The same with a mistyped password: the newcomer is given the command that lets the other
/// one back in, and that one has the newcomer's address for a name in this store.
#[test]
fn nor_does_a_mistyped_password_lead_to_it() {
    let scene = Scene::coming("r38-address-mistyped");
    deactivated_and_called(&scene, ADDRESS);
    let line = copied_by_address(&scene);
    scene.other.twist(|_| {
        let words = "Invalid identifier or password";
        Some(Reply::error(401, "AuthenticationRequired", words))
    });
    let said = pasted(&scene.dir, &line).stopped(&["Invalid identifier or password"]);
    let here = scene.here();
    let named = here.account(&scene.stays).unwrap().unwrap().handle;
    let activate = format!("solarpds activate here.db {}", scene.stays);
    assert!(
        !said.contains(&activate) && named.as_deref() != Some(ADDRESS),
        "the newcomer, {}, was told this:\n{said}\nand {} goes by {named:?} here now",
        scene.did,
        scene.stays
    );
}

/// She has moved here, and is active. The old server has not said that it let go of her, and
/// so she runs the same command again, as she was told to, with the name that it knows her by.
/// She goes by another here since. Whoever was turned off has taken the one that she had.
#[test]
fn a_name_that_she_had_until_lately_lets_nobody_else_back_in() {
    let scene = Scene::coming("r38-renamed");
    scene.copy().done();
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.server.deactivateAccount")
            .then(|| Reply::error(502, "BadGateway", "Bad gateway"))
    });
    let told = scene
        .finish()
        .stopped(&["has moved here", "Run this same command again"]);
    // `solarpds identity` with her new document.
    let here = scene.here();
    let mut state = scene.directory.state(&scene.did);
    state.also_known_as = vec!["at://renamed.test".to_owned()];
    let prev = plc::cid(scene.directory.log(&scene.did).last().unwrap()).unwrap();
    let ours = here.plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    scene.directory.take(&scene.did, op);
    let mut doc = Vec::new();
    assert!(plc::document(&scene.did, &state).encode(&mut doc));
    here.set_identity(&scene.did, Some("renamed.test"), &doc, now())
        .unwrap();
    deactivated_and_called(&scene, "mover.test");
    silent(&scene);
    let said = scene.finish().stopped(&["502"]);
    assert_eq!(
        active(&scene.here(), &scene.stays),
        Some(false),
        "{} was told this:\n{told}\nand the same command said this then:\n{said}",
        scene.did
    );
}

/// Somebody had an account here once, moved it away, and has it no more. The directory still
/// has the name for it that she goes by with the account that comes here now. Its operation
/// is taken, the answer is lost, and the old server is gone. She is active nowhere, and runs
/// the same command again, as she was told to.
#[test]
fn whoever_has_the_name_of_one_who_left_is_told_a_way_on() {
    let scene = Scene::coming("r38-left");
    pasted(
        &scene.dir,
        &format!("solarpds deactivate here.db {}", scene.stays),
    )
    .done();
    let ours = scene.here().plc_rotation_key().unwrap();
    let mut state = scene.directory.state(&scene.stays);
    state.also_known_as = vec!["at://mover.test".to_owned()];
    state.services[0].1.endpoint = "https://gone.test".to_owned();
    state = state.with_method("atproto", &own().public());
    publish(&scene, &state, &ours);

    scene.copy().done();
    let (directory, did) = (scene.directory.clone(), scene.did.clone());
    scene.directory.twist(move |req| {
        let reply = directory_does(&directory, req);
        Some(match directory.log(&did).len() {
            1 => reply,
            _ => Reply::error(504, "UpstreamTimeout", "Gateway Timeout"),
        })
    });
    let told = scene
        .finish()
        .stopped(&["run this same command again", "that finishes the move"]);
    straight(&scene);
    silent(&scene);
    let second = scene.finish().stopped(&["502"]);
    let first = scene.copy().stopped(&["502"]);
    assert!(
        active(&scene.here(), &scene.did) == Some(true)
            || (second.contains(&scene.did) && first.contains(&scene.did)),
        "{} is active nowhere, and was told this:\n{told}\nThe same command says this now:\n\
         {second}\nand the first run this:\n{first}",
        scene.did
    );
}

/// She had an account here before, by the name that she goes by now, and has turned it off.
/// The one that she uses now is at a server that is gone, and nothing of it is here yet. The
/// first run is given that name, and she does as it says for a server that is gone for good.
#[test]
fn an_older_account_of_hers_stays_off_when_the_first_run_finds_her_server_gone() {
    let scene = Scene::coming("r38-first");
    let older = make_account(
        &scene.dir,
        "here.db",
        "mover.test",
        "here.test",
        &scene.directory,
    );
    pasted(&scene.dir, &format!("solarpds deactivate here.db {older}")).done();
    silent(&scene);
    let said = scene.copy().stopped(&["502"]);
    let mut ran = String::new();
    for command in ["solarpds move-in", "solarpds activate"] {
        if said.contains(command) && ran.is_empty() {
            ran = pasted(&scene.dir, &printed(&said, command)).said;
        }
    }
    assert_eq!(
        active(&scene.here(), &older),
        Some(false),
        "she comes with {}, of which nothing is here, and was told this:\n{said}\nThat command said \
         this:\n{ran}",
        scene.did
    );
}
