//! Somebody was away at a server that has two addresses: the one that she knows it by, and
//! the one that the PLC directory has for it, as with many servers behind one door. She has
//! come home, and a copy of the store from while she was away is put back, so she is active
//! nowhere. She has deleted her account there since she came home, or that server is gone.
//!
//! `move-in` tells her of the two addresses, and what to do if they are one server. They
//! are, and she does that, as often as she is told to.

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
use review32_leave::{pasted, pds_does, printed, straight};

/// She lived here, went to the other server by its door, and came home by it. The copy is
/// from while she was away. Then neither of its addresses says anything but this.
fn put_back(name: &str, says: fn() -> Reply) -> (Scene, Pds) {
    let scene = Scene::going(name);
    straight(&scene);
    let door = Pds::start(&scene.dir, "other", &scene.directory);
    let host = scene.other.clone();
    door.twist(move |req| Some(pds_does(&host, req)));
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays], false);
    write(&scene.here(), &scene.did, &own, "one", "here", &[]);
    let mut out = scene.out_args();
    out[4] = &door.url;
    out.extend(["--address-in-did", &scene.other.url]);
    scene.run(out, &[]).done();
    assert_eq!(scene.directory.endpoint(&scene.did), scene.other.url);
    let run = |line: &str| pasted(&scene.dir, line).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let mut back = scene.in_args();
    back[3] = &door.url;
    scene.run(back.clone(), &[]).done();
    scene.run(back, &["--token", "x"]).done();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    scene.other.twist(move |_| Some(says()));
    door.twist(move |_| Some(says()));
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    (scene, door)
}

/// She begins with the first run or the second, by her DID, and does what is said for two
/// addresses of one server until she is active here, or has done it five times.
#[track_caller]
fn is_led_on(name: &str, says: fn() -> Reply, second: bool) {
    let (scene, door) = put_back(name, says);
    let mut line = format!(
        "solarpds move-in here.db --from {} --handle {} --password <password> --hostname here.test \
         --plc {}{}",
        door.url,
        scene.did,
        scene.directory.url,
        if second { " --token '<code>'" } else { "" }
    );
    let mut all = String::new();
    for _ in 0..5 {
        let said = pasted(&scene.dir, &line).said;
        all.push_str(&format!("$ {line}\n{said}\n"));
        if active(&scene.here(), &scene.did) == Some(true) {
            return;
        }
        // All of it, if nothing is asked; and the same command again, if no other is printed.
        let one = said.split("If the two are one server").last().unwrap();
        for begins in ["solarpds move-in", "solarpds activate"] {
            if one.contains(begins) {
                line = printed(one, begins);
            }
        }
    }
    panic!(
        "{} is active nowhere, and there is no end to it:\n{}",
        scene.did,
        all.replace(&scene.did, "<HER>")
            .replace(&door.url, "<THE DOOR>")
            .replace(&scene.other.url, "<THE SERVER BEHIND IT>")
    );
}

/// Nobody by that name, or not with that password.
fn no_account() -> Reply {
    let words = "Invalid identifier or password";
    Reply::error(401, "AuthenticationRequired", words)
}

fn gone() -> Reply {
    Reply::error(502, "BadGateway", "Bad gateway")
}

#[test]
fn whose_account_there_is_deleted_is_told_a_way_on_by_the_first_run() {
    is_led_on("r39-deleted-first", no_account, false);
}

#[test]
fn and_by_the_second() {
    is_led_on("r39-deleted-second", no_account, true);
}

#[test]
fn whose_server_is_gone_is_told_a_way_on_by_the_first_run() {
    is_led_on("r39-gone-first", gone, false);
}

/// The run by her name says of the same command with her DID that it `finishes the move
/// without` that server, if it does not answer then.
#[test]
fn and_by_the_second_too() {
    is_led_on("r39-gone-second", gone, true);
}
