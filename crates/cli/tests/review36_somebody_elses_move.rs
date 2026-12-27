//! The first run of `move-in` says what there is to do for an account that is active
//! nowhere, also when the old server does not let the account in. It does not know then
//! who is asking. If no account here goes by the name that was given, it takes the only
//! one whose move is not finished: that can be somebody else's.
//!
//! Here somebody was away when a copy of the store was made and has come home since, and
//! the copy was put back: her move is to be finished. Somebody else, from a third server,
//! moves in for the first time, and mistypes the password or finds that server asleep.
//! What is printed then is pasted as it is printed.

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
use review32_leave::{pasted, printed};
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};

/// Two people: the one of the scene, whose move home is to be finished once more, and
/// one who is on a third server and has never been here.
struct Two {
    scene: Scene,
    third: Pds,
    newcomer: String,
}

/// A key that the one who came home keeps for herself.
fn her_key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x61; 32]).unwrap()
}

impl Two {
    fn new(name: &str) -> Two {
        let scene = Scene::going(name);
        let run = |line: &str| pasted(&scene.dir, line).done();
        let own = scene.own();
        found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
        write(&scene.here(), &scene.did, &own, "one", "before", &[]);
        scene.leave(&[]).done();
        run(
            "solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db",
        );
        let there = scene.other.store();
        write(&there, &scene.did, &own, "two", "while away", &[]);
        let key = her_key().public().to_did_key();
        scene.run(scene.in_args(), &["--recovery-key", &key]).done();
        let last = ["--recovery-key", &key, "--token", "12345-ABCDE"];
        scene.run(scene.in_args(), &last).done();
        run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
        assert_eq!(active(&scene.here(), &scene.did), Some(false));

        let third = Pds::start(&scene.dir, "third", &scene.directory);
        let newcomer = make_account(
            &scene.dir,
            "third.db",
            "newcomer.test",
            "third.test",
            &scene.directory,
        );
        Two {
            scene,
            third,
            newcomer,
        }
    }

    /// The first run of `move-in` for the newcomer.
    fn newcomer_copies(&self) -> Ran {
        let mut args = self.scene.in_args();
        for (at, word) in [(3, self.third.url.as_str()), (5, "newcomer.test")] {
            args[at] = word;
        }
        self.scene.run(args, &[])
    }
}

/// The newcomer has a code by now, runs the first half once more, as it says to for a
/// picture that did not come, and mistypes the password. The command that is printed has
/// the newcomer's name in it, and the recovery key of the other one.
#[test]
fn a_mistyped_password_gives_nobody_a_key_to_somebody_elses_identity() {
    let two = Two::new("r36-key");
    let scene = &two.scene;
    two.newcomer_copies().done();
    two.third.twist(|_| {
        Some(Reply::error(
            401,
            "AuthenticationRequired",
            "Invalid identifier or password",
        ))
    });
    let said = two
        .newcomer_copies()
        .stopped(&["Invalid identifier or password"]);
    two.third.straight();
    if !said.contains("solarpds move-in") {
        return;
    }
    let line = printed(&said, "solarpds move-in");
    let ran = pasted(&scene.dir, &line);
    let state = scene.directory.state(&two.newcomer);
    let hers = her_key();
    assert!(
        !state.rotation_keys.contains(&hers.public().to_did_key()),
        "the newcomer, {}, mistyped the password and was told this:\n{said}\nThat command, with \
         the right password and the code, said this:\n{}\nand the identity of the newcomer has \
         these rotation keys now, of which the first is that of {}: {:?}. An operation that is \
         signed with it is good: {}",
        two.newcomer,
        ran.said,
        scene.did,
        state.rotation_keys,
        can_change(scene, &two.newcomer, &hers),
    );
}

/// Whether whoever has this key can have an identity name a server of theirs.
fn can_change(scene: &Scene, did: &str, key: &SigningKey) -> bool {
    let mut log = scene.directory.log(did);
    let mut state = scene.directory.state(did);
    state.services[0].1.endpoint = "https://elsewhere.test".to_owned();
    let prev = plc::cid(log.last().unwrap()).unwrap();
    log.push(plc::sign(&state.operation(Some(&prev)), key).unwrap());
    let now = plc::check_log(did, &log).ok().flatten();
    now.is_some_and(|now| now.pds() == Some("https://elsewhere.test"))
}

/// The server that the newcomer comes from does not answer. What is printed finishes the
/// move of the other one, without the server that she came from, which does answer.
#[test]
fn a_server_that_is_asleep_does_not_have_somebody_elses_move_finished_without_hers() {
    let two = Two::new("r36-asleep");
    let scene = &two.scene;
    two.third
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    let said = two.newcomer_copies().stopped(&["502"]);
    let mut ran = String::new();
    if said.contains("solarpds move-in") {
        ran = pasted(&scene.dir, &printed(&said, "solarpds move-in")).said;
    }
    // And then she does what is right for her.
    let hers = scene.copy();
    let mut finished = String::new();
    if hers.said.contains("solarpds move-in") {
        finished = pasted(&scene.dir, &printed(&hers.said, "solarpds move-in")).said;
    }
    assert_eq!(active(&scene.here(), &scene.did), Some(true));
    assert_eq!(
        notes(&scene.here(), &scene.did, &scene.own()),
        ["one", "two"],
        "the newcomer was told this:\n{said}\nThat command said this:\n{ran}\nand then the first \
         run of the one who came home, {}, says this:\n{}\n{finished}",
        scene.did,
        hers.said
    );
}

/// The same without a command that is not the newcomer's: the second run that was printed
/// for the newcomer, with a code that is good, while the server the newcomer comes from is
/// asleep. This is so from before the first run said anything of the kind.
#[test]
fn nor_does_the_newcomers_own_second_run_while_that_server_is_asleep() {
    let two = Two::new("r36-second");
    let scene = &two.scene;
    let line = printed(&two.newcomer_copies().done(), "solarpds move-in");
    two.third
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    let ran = pasted(&scene.dir, &line).stopped(&["502"]);
    assert_eq!(
        active(&scene.here(), &scene.did),
        Some(false),
        "the newcomer, {}, ran this:\n{line}\nand it said this of somebody else:\n{ran}",
        two.newcomer
    );
}

/// The one of the scene has the directory say that they go by the newcomer's name, which
/// anybody can. The newcomer's first run is refused, and what is printed is run.
fn by_the_newcomers_name(name: &str, copied: bool) {
    let two = Two::new(name);
    let scene = &two.scene;
    let (key, log) = (her_key(), scene.directory.log(&scene.did));
    let mut state = scene.directory.state(&scene.did);
    state.also_known_as = vec!["at://newcomer.test".to_owned()];
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &key).unwrap();
    scene.directory.take(&scene.did, op);

    if copied {
        two.newcomer_copies().done();
    }
    two.third.twist(|_| {
        let words = "Invalid identifier or password";
        Some(Reply::error(401, "AuthenticationRequired", words))
    });
    let said = two.newcomer_copies().stopped(&["Invalid identifier"]);
    // Nothing is printed that could be run, and each is shown with what tells them apart.
    assert!(!said.contains("solarpds move-in"), "{said}");
    assert!(!said.contains("solarpds activate"), "{said}");
    let known = format!("{} (newcomer.test, mover.test in this store)", scene.did);
    assert!(said.contains(&known), "{said}");
    let is_away = format!(
        "{} (newcomer.test) goes by that name too and is here, but the directory names \
         \"https://third.test\" for it",
        two.newcomer
    );
    assert_eq!(said.contains(&is_away), copied, "{said}");
    two.third.straight();
    let keys = scene.directory.state(&two.newcomer).rotation_keys;
    assert!(!keys.contains(&key.public().to_did_key()), "{said}");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
}

/// The newcomer is on the way here, from a server that is in the directory by another
/// address than the one that was given.
#[test]
fn nor_does_one_who_says_that_they_go_by_the_newcomers_name() {
    by_the_newcomers_name("r36-name", true);
}

/// Of the newcomer nothing is here yet.
#[test]
fn nor_before_anything_of_the_newcomer_is_here() {
    by_the_newcomers_name("r36-name-first", false);
}
