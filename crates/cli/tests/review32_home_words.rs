//! What moving in and coming home print, where it is not so.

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
mod review32_home;

use mover::*;
use review31_moving::Scene;
use review32_home::*;

#[test]
fn what_is_said_to_be_as_it_was_is() {
    let scene = Scene::going("as-it-was");
    let own = scene.own();
    let here = scene.here();
    found(&here, &scene.did, &own, &[FAR], false);
    write(&here, &scene.did, &own, "first", "x", &[]);
    drop(here);
    scene.leave(&[]).done();
    let copied = scene.run(scene.in_args(), &["--without-spaces"]).done();
    let second = [&["--without-spaces"], &TOKEN[..]].concat();
    let moved = scene.run(scene.in_args(), &second).done();
    println!("{copied}\n{moved}");
    // The space went along, and only what was written in it stayed.
    let export = format!("solarpds spaces export here.db {}", scene.did);
    for said in [&copied, &moved] {
        assert!(!said.contains("is as it was"), "{said}");
        let of = said.split("the space itself is not here").nth(1).unwrap();
        assert!(of.contains(&own) && of.contains("deleted"), "{said}");
        assert!(of.contains(&export), "{said}");
    }
    let here = scene.here();
    assert_eq!(members(&here, &own), None);
    assert_eq!(notes(&here, &scene.did, &own), ["first"]);
}

#[test]
fn the_count_of_what_is_here_is_so() {
    let scene = Scene::coming("count");
    let (own, far) = (scene.own(), scene.far());
    let there = scene.other.store();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &far, "first", "x", &[]);
    drop(there);
    let ran = scene.run(
        scene.in_args(),
        &["--leave-space", &own, "--leave-space", &far],
    );
    let said = ran.done();
    assert!(
        said.contains("2 spaces") && said.contains("and 0 of them are here"),
        "{said}"
    );
}

#[test]
fn pictures_of_a_space_brought_by_its_name_alone_come_too() {
    let scene = Scene::going("by-name");
    let far = scene.far();
    write(&scene.here(), &scene.did, &far, "first", "x", &[]);
    scene.leave(&["--without-spaces"]).done();
    write(
        &scene.other.store(),
        &scene.did,
        &far,
        "new",
        "x",
        &[b"a picture"],
    );
    scene
        .other
        .twist(|req| (req.nsid == LIST).then(|| Reply::json(&serde_json::json!({"spaces": []}))));
    let ran = scene.run(scene.in_args(), &["--replace-space", &far]);
    println!("{}", ran.said);
    let here = scene.here();
    let who = here.account(&scene.did).unwrap().unwrap();
    let mut missing = 0;
    here.space_missing_blobs(&who, &mut |_, _| missing += 1)
        .unwrap();
    assert_eq!(missing, 0);
}
