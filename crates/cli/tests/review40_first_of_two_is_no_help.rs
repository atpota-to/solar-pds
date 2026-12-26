//! As in `review39_came_by_two_servers.rs`: she was at one server, went on to a second, and
//! comes here from there for the first time. The directory takes the operation of the second
//! run and no answer comes back, so she is active at the second server still. She begins again
//! with the address of the first. Here that one is gone, or has no account of hers any more
//! since she left it.
//!
//! She does what is printed until she is active here. The directory's log, which every one of
//! these runs has read, says that she was at the second server last.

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
use review32_leave::{directory_does, pasted, printed, straight};

#[track_caller]
fn is_told_of_the_second(name: &str, says: fn() -> Reply) {
    let dir = TempDir::new(name);
    let directory = Directory::start();
    let second = Pds::start(&dir, "other", &directory);
    let first = Pds::start(&dir, "earlier", &directory);
    drop(solarpds_store::Store::open(&dir.file("here.db")).unwrap());
    let did = make_account(&dir, "earlier.db", "mover.test", "earlier.test", &directory);
    let stays = make_account(&dir, "here.db", "stays.test", "here.test", &directory);
    let scene = Scene {
        dir,
        directory,
        other: second,
        did,
        stays,
    };
    straight(&scene);
    let out = format!(
        "solarpds move-out earlier.db {} --to {} --password <password> --yes --plc {}",
        scene.did, scene.other.url, scene.directory.url
    );
    pasted(&scene.dir, &out).done();
    let line = printed(&scene.copy().done(), "solarpds move-in");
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
    pasted(&scene.dir, &line).stopped(&["may have taken"]);
    straight(&scene);
    first.twist(move |_| Some(says()));

    let mut line = line
        .replace(&scene.other.url, &first.url)
        .replace("--handle mover.test", &format!("--handle {}", scene.did))
        .replace(" --token '<code>'", "");
    let mut all = String::new();
    while active(&scene.here(), &scene.did) == Some(false) {
        assert!(all.lines().count() < 40, "there is no end to it:\n{all}");
        let said = pasted(&scene.dir, &line).said;
        all.push_str(&format!("$ {line}\n{said}\n"));
        let activate = said.contains("`solarpds activate");
        let begins = ["solarpds move-in", "solarpds activate"][usize::from(activate)];
        if said.contains(begins) {
            line = printed(&said, begins);
        }
    }
    let there = active(&scene.other.store(), &scene.did);
    assert!(
        there == Some(false) || all.contains(&scene.other.url),
        "she is active here, and at the second server too, {}, which nothing names:\n{}",
        scene.other.url,
        all.replace(&scene.did, "<HER>")
    );
}

#[test]
fn whoever_gives_the_address_of_the_first_which_is_gone_is_told_of_the_second() {
    is_told_of_the_second("r40-first-gone", || {
        Reply::error(502, "BadGateway", "Bad gateway")
    });
}

#[test]
fn and_so_is_whoever_has_no_account_at_the_first_any_more() {
    is_told_of_the_second("r40-first-deleted", || {
        let words = "Invalid identifier or password";
        Reply::error(401, "AuthenticationRequired", words)
    });
}
