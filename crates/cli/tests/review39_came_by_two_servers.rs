//! Somebody was at one server, went on to a second, and comes here from there, for the
//! first time. The directory takes the operation of the second run and no answer comes
//! back, so she goes on writing at the second server for a while, where she is active
//! still. Then she begins again, with the address of the first, which has her account as
//! she left it and lets her in. The directory's log, which is read in every run, says which
//! server she was at last.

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

#[test]
fn whoever_gives_the_address_of_the_first_has_all_of_it_or_is_told_of_the_second() {
    let dir = TempDir::new("r39-two-servers");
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
    let own = scene.own();
    found(&first.store(), &scene.did, &own, &[&scene.stays], false);
    write(&first.store(), &scene.did, &own, "one", "at the first", &[]);
    let out = format!(
        "solarpds move-out earlier.db {} --to {} --password <password> --yes --plc {}",
        scene.did, scene.other.url, scene.directory.url
    );
    pasted(&scene.dir, &out).done();
    let there = scene.other.store();
    write(&there, &scene.did, &own, "two", "at the second", &[]);

    // The operation of the second run is taken, and the answer to it is lost.
    let line = printed(&scene.copy().done(), "solarpds move-in");
    let (plc, did) = (scene.directory.clone(), scene.did.clone());
    let before = plc.log(&did).len();
    scene.directory.twist(move |req| {
        let reply = directory_does(&plc, req);
        let took = plc.log(&did).len() != before;
        Some(if took {
            Reply::error(504, "UpstreamTimeout", "Gateway Timeout")
        } else {
            reply
        })
    });
    pasted(&scene.dir, &line).stopped(&["may have taken"]);
    straight(&scene);
    assert_eq!(active(&there, &scene.did), Some(true));
    write(&there, &scene.did, &own, "late", "at the second", &[]);

    let line = line
        .replace(&scene.other.url, &first.url)
        .replace(" --token '<code>'", "");
    let mut said = pasted(&scene.dir, &line).said;
    if !said.contains(&scene.other.url) {
        let line = printed(&said, "solarpds move-in");
        said.push_str(&format!("$ {line}\n{}", pasted(&scene.dir, &line).said));
    }
    let has = notes(&scene.here(), &scene.did, &own);
    let (here, at_second) = (
        active(&scene.here(), &scene.did),
        active(&there, &scene.did),
    );
    assert!(
        said.contains(&scene.other.url) || (has.len() == 3 && at_second == Some(false)),
        "active here: {here:?}, active at the second server, {}: {at_second:?}, and here is {has:?} \
         of one, two and late. She was told this:\n$ {line}\n{said}",
        scene.other.url
    );
}
