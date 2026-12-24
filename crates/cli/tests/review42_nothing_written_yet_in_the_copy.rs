//! The other server is put back to a copy of itself, as whoever runs it may have to. What it
//! has lost of a space is asked about if the account had written anything in the space by the
//! day of the copy: the repo is at an earlier revision than it was. If it had made the space
//! and written nothing in it yet, there is no repo there, and that is taken for what the
//! account has done since.
//!
//! `docs/identity.md` tells of a space that is missing there, of what was written in somebody
//! else's, and of one that was written in again since. This is none of these.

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
use review32_leave::{pasted, straight};

/// She is at the other server and makes a space there, of which that server's copy has this
/// much. Then she writes in it.
fn away(name: &str, by_then: &[&str]) -> (Scene, String) {
    let scene = Scene::going(name);
    straight(&scene);
    scene.leave(&[]).done();
    let (own, there) = (scene.own(), scene.other.store());
    found(&there, &scene.did, &own, &[&scene.stays], false);
    for key in by_then {
        write(&there, &scene.did, &own, key, "in the copy", &[]);
    }
    drop(there);
    let copies = "solarpds wind-down other.db && mkdir copy && cp other.db copy/ && \
                  solarpds wake other.db";
    pasted(&scene.dir, copies).done();
    let there = scene.other.store();
    write(&there, &scene.did, &own, "since", "after the copy", &[]);
    (scene, own)
}

/// The other server is put back to its copy.
fn put_back(scene: &Scene) {
    let line = "rm -f other.db other.db-* && cp copy/other.db . && solarpds wake other.db";
    pasted(&scene.dir, line).done();
}

/// The first run has brought all of it here, and she has not come to the second yet when that
/// server is put back. She runs the first again.
fn comes(name: &str, by_then: &[&str]) -> (Vec<String>, String) {
    let (scene, own) = away(name, by_then);
    scene.copy().done();
    let had = notes(&scene.here(), &scene.did, &own);
    assert!(had.contains(&"since".to_owned()));
    put_back(&scene);
    let said = scene.copy().said;
    (notes(&scene.here(), &scene.did, &own), said)
}

/// She is home, and that server is put back. She goes there again.
fn goes(name: &str, by_then: &[&str]) -> (Vec<String>, String) {
    let (scene, own) = away(name, by_then);
    scene.copy().done();
    scene.finish().done();
    put_back(&scene);
    let line = format!("solarpds deactivate other.db {}", scene.did);
    pasted(&scene.dir, &line).done();
    let said = scene.leave(&[]).said;
    let at = if active(&scene.here(), &scene.did) == Some(true) {
        scene.here()
    } else {
        scene.other.store()
    };
    (notes(&at, &scene.did, &own), said)
}

/// So it is where the copy has a record of hers: she is asked, and nothing is changed.
#[test]
fn whoever_had_written_in_it_by_then_is_asked() {
    for (has, said) in [comes("r42-in-one", &["one"]), goes("r42-out-one", &["one"])] {
        assert!(said.contains("--replace-space"), "{said}");
        assert_eq!(has, ["one", "since"], "{said}");
    }
}

/// What is here is all that there is of it by then, and it is deleted.
#[test]
fn what_a_first_run_had_brought_is_still_here_after_another() {
    let (has, said) = comes("r42-in-none", &[]);
    assert_eq!(
        has,
        ["since"],
        "what she had written is at neither server now, and she was not asked:\n{said}"
    );
}

/// What she had written stays in the store that she leaves, where nobody is served it.
#[test]
fn what_she_wrote_is_where_she_is_after_she_has_gone_there_again() {
    let (has, said) = goes("r42-out-none", &[]);
    assert_eq!(
        has,
        ["since"],
        "what she had written is not where she is now, and she was not asked:\n{said}"
    );
}
