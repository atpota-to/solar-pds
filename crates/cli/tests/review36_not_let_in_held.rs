//! What the first run of `move-in` says to somebody who mistyped the password on an
//! ordinary first move: that, and nothing of the others who have an account here. Two of
//! those are deactivated on purpose, and one has moved away for good.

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

/// Somebody who is to come here from a server that refuses the password.
fn refused(name: &str) -> Scene {
    let scene = Scene::coming(name);
    scene.other.twist(|_| {
        Some(Reply::error(
            401,
            "AuthenticationRequired",
            "Invalid identifier or password",
        ))
    });
    scene
}

/// The refusal, and not a word after it.
#[track_caller]
fn only_that(ran: Ran) {
    let said = ran.stopped(&["Invalid identifier or password"]);
    assert!(said.trim_end().ends_with("or password"), "{said}");
    assert_eq!(said.trim_end().lines().count(), 1, "{said}");
}

#[test]
fn nothing_is_said_of_who_is_deactivated_here_on_purpose_or_has_moved_away() {
    let scene = refused("r36-held");
    let run = |args: &[&str]| scene.run(args.to_vec(), &[]).done();
    let to = Pds::start(&scene.dir, "elsewhere", &scene.directory);
    let made =
        |name: &str| make_account(&scene.dir, "here.db", name, "here.test", &scene.directory);
    let (gone, idle) = (made("gone.test"), made("idle.test"));
    run(&[
        "move-out",
        "--yes",
        "here.db",
        &gone,
        "--to",
        &to.url,
        "--password",
        "the-password",
        "--plc",
        &scene.directory.url,
    ]);
    run(&["deactivate", "here.db", &scene.stays]);
    run(&["deactivate", "here.db", &idle]);
    only_that(scene.copy());
}

#[test]
fn a_store_that_is_not_there_is_not_made() {
    let scene = refused("r36-held-none");
    let mut args = scene.in_args();
    args[1] = "none.db";
    only_that(scene.run(args, &[]));
    let names = std::fs::read_dir(&scene.dir.0).unwrap();
    let made = names
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("none"))
        .count();
    assert_eq!(made, 0);
}

#[test]
fn a_directory_that_is_ill_takes_nothing_from_what_is_said() {
    let scene = refused("r36-held-ill");
    let run = |args: &[&str]| scene.run(args.to_vec(), &[]).done();
    run(&["deactivate", "here.db", &scene.stays]);
    scene
        .directory
        .twist(|_| Some(Reply::error(502, "BadGateway", "Bad gateway")));
    only_that(scene.copy());
}
