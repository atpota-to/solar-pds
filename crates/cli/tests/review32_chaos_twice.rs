//! Somebody who has moved, and wrote nothing in public since, moves again.
//! Their public repo is still signed with the key of the server they left
//! first, as it is at every PDS until the next write, and `move-in` holds it
//! against the key their identity names now. It says that the signature does
//! not verify, and not what to do. Whoever uses spaces and nothing else is
//! always one of them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::duplicate_mod
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
#[path = "../../server/tests/space_support/home.rs"]
mod home;
mod mover;
#[allow(dead_code, unused_imports)]
mod review32_chaos;
#[path = "../../server/tests/space_support/mod.rs"]
mod space_support;

use review32_chaos::{NOTE, Template, World, be_a_server, outside, own_clock};
use serde_json::json;

/// The process that is one of the servers.
#[test]
fn a_server() {
    be_a_server();
}

/// Moves somebody from the third server to the second and then to the first.
/// They write something in public between the two if `writes`.
fn moves_twice(writes: bool) -> Result<String, String> {
    let template = Template::new();
    let loud = std::env::var_os("CHAOS_LOUD").is_some();
    let mut world = World::new(&template, own_clock(), 1, loud);
    world.sign_anew = false;
    let who = world.people.iter().position(|one| one.home == 2).unwrap();
    let door = world.door(who);
    world.move_in(who, 1, &door, false).unwrap();
    world.move_in(who, 1, &door, true).unwrap();
    if writes {
        let note = world.dir.file("note.json");
        let text = json!({"$type": NOTE, "text": "here I am"}).to_string();
        std::fs::write(&note, text).unwrap();
        let did = world.people[who].did.clone();
        let note = note.to_str().unwrap();
        world
            .command(1, &["write", "s1.db", &did, "create", NOTE, note])
            .unwrap();
    }
    let door = world.door(who);
    let said = world.move_in(who, 0, &door, false);
    println!("{said:?}");
    said
}

/// With a post in between it goes.
#[test]
fn whoever_wrote_since_the_first_move_moves_again() {
    if outside("whoever_wrote_since_the_first_move_moves_again") {
        return;
    }
    moves_twice(true).unwrap();
}

/// Without one it does not.
#[test]
fn whoever_wrote_nothing_since_the_first_move_moves_again() {
    if outside("whoever_wrote_nothing_since_the_first_move_moves_again") {
        return;
    }
    moves_twice(false).expect("nobody can take them in");
}
