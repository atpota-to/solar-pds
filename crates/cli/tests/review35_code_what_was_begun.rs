//! `move-out` has begun to send a space of the account's own to a server that has one of
//! that name from before, and the repo is refused. The policy and the members there are
//! those from here by then, over what is written there. The next run leaves the space,
//! and says once more who can read what, as `docs/identity.md` has it: "Both commands say
//! so of such a space, also with `--without-spaces`".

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

/// Who is in the space here.
const LATER: &str = "did:plc:laterlaterlaterlaterlate";

/// What is said of a space that an earlier run had begun to send.
const LEFT: &str = "Look with an app at who is in there";

/// The other server takes no repo in a space for now.
fn no_repo(scene: &Scene) {
    scene.other.twist(|req| {
        (req.nsid == "com.atproto.space.importRepo")
            .then(|| Reply::error(504, "UpstreamTimeout", "Gateway Timeout"))
    });
}

/// Neither server knows of the space of that name at the other. The owner says that the
/// one from here is to take the place of the one there, and leaves it after all.
#[test]
fn it_is_said_of_a_space_that_was_to_take_the_place_of_another() {
    let scene = Scene::going("r35-begun");
    let (own, there) = (scene.own(), scene.other.store());
    // She was there once, and had no space here then.
    scene.leave(&[]).done();
    found(&there, &scene.did, &own, &[FAR], false);
    write(&there, &scene.did, &own, "secret", "secret", &[]);
    scene.run(scene.in_args(), &["--without-spaces"]).done();
    let last = ["--without-spaces", "--token", "12345-ABCDE"];
    scene.run(scene.in_args(), &last).done();
    found(&scene.here(), &scene.did, &own, &[LATER], false);
    write(&scene.here(), &scene.did, &own, "letters", "letters", &[]);
    scene.leave(&[]).stopped(&["is to be said first"]);
    no_repo(&scene);
    let first = scene
        .leave(&["--replace-space", &own])
        .stopped(&["could not be brought to"]);
    scene.other.straight();
    let said = scene.leave(&["--leave-space", &own]).done();

    assert_eq!(active(&there, &scene.did), Some(true));
    assert!(notes(&there, &scene.did, &own).contains(&"secret".to_owned()));
    let who = members(&there, &own).unwrap();
    assert!(who.contains(&LATER.to_owned()), "{who:?}\n{first}");
    assert!(
        said.contains(LEFT),
        "LATER can read there what was written there before, and the run that has it so does not \
         say it:\n{said}\nand the one before said:\n{first}"
    );
}
