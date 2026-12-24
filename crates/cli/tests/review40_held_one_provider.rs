//! What held: somebody whose account has always been with one provider. The PLC directory's log
//! has the address that everybody there signs in at, and later the one of the server that the
//! account was given, and only the first is known to whoever has the account. The directory
//! takes the operation of the second run, and gives no answer.
//!
//! The first time that she comes here the same command finishes the move, and names the other
//! address. The second time, after she went back and came home, it asks which it is. Whatever
//! she does of what is printed, she is active here at the end and not there.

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

use common::TempDir;
use mover::*;
use review31_moving::Scene;
use review32_leave::{directory_does, pasted, pds_does, printed, straight, whereabouts};
use solarpds_repo::plc;

/// She has moved, but for the answer of the directory. Gives the address that she knows, and
/// her second command.
fn unanswered(name: &str, twice: bool) -> (Scene, String, String) {
    let dir = TempDir::new(name);
    let directory = Directory::start();
    let other = Pds::start(&dir, "other", &directory);
    let door = Pds::start(&dir, "other", &directory);
    drop(solarpds_store::Store::open(&dir.file("here.db")).unwrap());
    let did = make_account(&dir, "other.db", "mover.test", "other.test", &directory);
    let stays = make_account(&dir, "here.db", "stays.test", "here.test", &directory);
    let key = other.store().plc_rotation_key().unwrap();
    for url in [&door.url, &other.url] {
        let mut state = directory.state(&did);
        state.services[0].1.endpoint = url.clone();
        let prev = plc::cid(directory.log(&did).last().unwrap()).unwrap();
        let op = plc::sign(&state.operation(Some(&prev)), &key).unwrap();
        directory.take(&did, op);
    }
    let scene = Scene {
        dir,
        directory,
        other,
        did,
        stays,
    };
    straight(&scene);
    let host = scene.other.clone();
    door.twist(move |req| Some(pds_does(&host, req)));
    let own = scene.own();
    found(&scene.other.store(), &scene.did, &own, &[FAR], false);
    let comes = format!(
        "solarpds move-in here.db --from {} --handle mover.test --password <password> --hostname \
         here.test --plc {}",
        door.url, scene.directory.url
    );
    let run = |line: &str| pasted(&scene.dir, line).done();
    if twice {
        run(&printed(&run(&comes), "solarpds move-in"));
        let mut out = scene.out_args();
        out[4] = &door.url;
        scene.run(out, &[]).done();
    }
    write(&scene.other.store(), &scene.did, &own, "one", "there", &[]);
    let second = printed(&run(&comes), "solarpds move-in");
    let (plc, who) = (scene.directory.clone(), scene.did.clone());
    let before = plc.log(&who).len();
    scene.directory.twist(move |req| {
        let reply = directory_does(&plc, req);
        Some(if plc.log(&who).len() == before {
            reply
        } else {
            Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
        })
    });
    pasted(&scene.dir, &second).stopped(&["may have taken"]);
    straight(&scene);
    write(&scene.other.store(), &scene.did, &own, "two", "there", &[]);
    (scene, door.url, second)
}

#[track_caller]
fn is_here_alone(scene: &Scene, said: &str) {
    let so = whereabouts(scene);
    assert!(so.here && !so.there, "{so:?}\n{said}");
    let notes = notes(&scene.here(), &scene.did, &scene.own());
    assert_eq!(notes, ["one", "two"], "{said}");
}

#[test]
fn the_first_time_the_same_command_finishes_it_and_the_other_address_does_no_harm() {
    let (scene, door, second) = unanswered("r40-provider-once", false);
    let said = pasted(&scene.dir, &second).done();
    is_here_alone(&scene, &said);
    // If she takes the two for two servers, she runs it once more.
    let more = format!(
        "with --from {}, which deactivates it there",
        scene.other.url
    );
    says(&said, &more);
    let said = pasted(&scene.dir, &second.replace(&door, &scene.other.url)).done();
    is_here_alone(&scene, &said);
}

#[test]
fn the_second_time_either_of_the_two_ways_leads_here() {
    for one in [false, true] {
        let (scene, door, second) = unanswered(&format!("r40-provider-twice-{one}"), true);
        let said = pasted(&scene.dir, &second).stopped(&["If that is another server"]);
        let (other, same) = said.split_once("If the two are one server").unwrap();
        let mut line = printed(if one { same } else { other }, "solarpds move-in");
        assert_eq!(line.contains(&door), one, "{line}");
        if !one {
            let said = pasted(&scene.dir, &line).stopped(&["This finishes the move"]);
            line = printed(&said, "solarpds move-in");
        }
        let said = pasted(&scene.dir, &line).done();
        is_here_alone(&scene, &said);
    }
}
