//! Somebody was away when a copy of the store was made and has come home since, and the
//! copy was put back. What she wrote in her space while she was away is only at the other
//! server, and the command that finishes her move once more brings it. That server is
//! asleep for an hour when she runs `move-in`, or is started again. The first run says
//! that it does not answer, and then gives her the command that finishes the move without
//! it. Before that was printed there, all it said was that the server does not answer.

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

/// Somebody who left, was away when the copy was made, wrote in her space there, took
/// somebody out of it there, and came home; and a store that was put back to that copy.
fn put_back(name: &str) -> Scene {
    let scene = Scene::going(name);
    let run = |line: &str| pasted(&scene.dir, line).done();
    let own = scene.own();
    found(&scene.here(), &scene.did, &own, &[&scene.stays, FAR], false);
    write(&scene.here(), &scene.did, &own, "one", "before", &[]);
    scene.leave(&[]).done();
    run("solarpds wind-down here.db && mkdir copy && cp here.db copy/ && solarpds wake here.db");
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "while away", &[]);
    let hosted = there.hosted_space(space(&own)).unwrap().unwrap();
    let out = solarpds_syntax::Did::new(FAR).unwrap();
    there.space_members_remove(&hosted, &[out], now()).unwrap();
    scene.copy().done();
    scene.finish().done();
    run("rm -f here.db here.db-* && cp copy/here.db . && solarpds wake here.db");
    assert_eq!(active(&scene.here(), &scene.did), Some(false));
    scene
}

/// Does what is printed, if anything is, and says what that came to.
fn as_printed(scene: &Scene, said: &str) -> String {
    if said.contains("solarpds move-in") {
        pasted(&scene.dir, &printed(said, "solarpds move-in")).said
    } else {
        String::new()
    }
}

/// What is to be so in the end.
#[track_caller]
fn has_all(scene: &Scene, said: &str) {
    let (here, own) = (scene.here(), scene.own());
    assert_eq!(active(&here, &scene.did), Some(true), "{said}");
    let has = (notes(&here, &scene.did, &own), members(&here, &own));
    let stays = vec![scene.stays.clone()];
    let wanted = (vec!["one".to_owned(), "two".to_owned()], Some(stays));
    assert_eq!(has, wanted, "{said}");
}

/// The other server is awake: all of it comes.
#[test]
fn whoever_finds_the_other_server_awake_has_all_of_it() {
    let scene = put_back("r36-awake");
    let first = scene.copy().said;
    let last = as_printed(&scene, &first);
    has_all(&scene, &format!("{first}\n{last}"));
}

/// It is asleep, and answers again an hour later.
#[test]
fn whoever_finds_it_asleep_and_does_what_is_printed_has_all_of_it_an_hour_later() {
    let scene = put_back("r36-asleep");
    scene
        .other
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    let first = scene.copy().said;
    let warned = first.contains("without what");
    let last = if warned {
        String::new()
    } else {
        as_printed(&scene, &first)
    };
    scene.other.straight();
    let again = scene.copy().said;
    let then = as_printed(&scene, &again);
    let same = scene.finish().said;
    has_all(
        &scene,
        &format!(
            "while it slept the first run said:\n{first}\nand the command that it printed \
             said:\n{last}\nOnce it answered the first run said:\n{again}\n{then}\nand the last \
             run:\n{same}"
        ),
    );
}

/// She mistypes the address, and nobody is there. The command that is printed has that
/// address in it. Run as it is printed, and then with the right one, all of it is to come.
#[test]
fn whoever_mistypes_the_address_and_does_what_is_printed_has_all_of_it_with_the_right_one() {
    let scene = put_back("r36-typo");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let nobody = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let mut args = scene.in_args();
    args[3] = &nobody;
    let first = scene.run(args, &[]).said;
    let last = if first.contains("without what") {
        String::new()
    } else {
        as_printed(&scene, &first)
    };
    let again = scene.copy().said;
    let then = as_printed(&scene, &again);
    has_all(
        &scene,
        &format!(
            "with an address at which nobody is the first run said:\n{first}\nand the command that \
             it printed said:\n{last}\nWith the right one the first run said:\n{again}\n{then}"
        ),
    );
}
