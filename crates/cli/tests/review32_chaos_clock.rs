//! A clock that is two minutes wrong for as long as five minutes, and what is
//! lost of what somebody wrote meanwhile. Word of a write is signed with a
//! token that is good for a minute. While the clock of either of the two
//! servers is further off than that, the host of the space answers 401, and
//! the second 401 in a row, a minute later, is taken for its last word.
//! Nothing brings it up again after the clocks are right, and nothing says
//! that it was given up.
//!
//! Three small histories in the real program, with a control for each kind of
//! trouble that is waited out as it should be.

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

use review32_chaos::{NOTE, Stop, Template, World, be_a_server, outside, own_clock};
use serde_json::json;
use solarpds_syntax::SpaceRef;
use std::time::Duration;

/// The process that is one of the servers.
#[test]
fn a_server() {
    be_a_server();
}

/// What goes wrong while somebody writes.
#[derive(Clone, Copy)]
enum Trouble {
    /// A server's clock is this many seconds ahead.
    Clock(usize, i64),
    /// The host does not run.
    Away,
}

/// Has somebody on the second server write once in a space on the first that
/// is open to all, while something is wrong for five minutes, and says at what
/// revision their repo is, at which the host knows it two weeks later, and
/// what the writer's owner is told is still to be heard.
fn after(trouble: Trouble) -> (String, Option<String>, String) {
    let template = Template::new();
    let mut world = World::new(
        &template,
        own_clock(),
        1,
        std::env::var_os("CHAOS_LOUD").is_some(),
    );
    let host = world.people.iter().position(|one| one.home == 0).unwrap();
    let writer = world.people.iter().position(|one| one.home == 1).unwrap();
    world.sign_in(host).unwrap();
    world.sign_in(writer).unwrap();
    let made = world.post(
        host,
        "space.createSpace",
        &json!({"spaceType": "com.example.room", "skey": "open", "policy": {
            "$type": "com.atproto.memberspace.policy", "publicRead": true, "publicWrite": true,
            "publishMembers": false, "publishPolicy": true,
        }}),
    );
    let space = made.unwrap().json()["space"].as_str().unwrap().to_owned();

    match trouble {
        Trouble::Clock(n, ahead) => world.set_clock(n, ahead),
        Trouble::Away => world.stop(0, Stop::Killed),
    }
    let did = world.people[writer].did.clone();
    let wrote = world.post(
        writer,
        "space.putRecord",
        &json!({"space": space, "repo": did, "collection": NOTE, "rkey": "one",
            "record": {"$type": NOTE, "text": "is anybody there?"}}),
    );
    assert_eq!(wrote.unwrap().status, 200);
    for _ in 0..5 {
        world.quiet();
        world.pass(Duration::from_secs(61));
    }
    match trouble {
        Trouble::Clock(n, _) => world.set_clock(n, 0),
        Trouble::Away => world.start(0),
    }
    for _ in 0..14 * 6 {
        world.quiet();
        world.pass(Duration::from_secs(4 * 3600));
    }
    world.quiet();

    for sent in &world.net.state().sent {
        if sent.url.ends_with("notifyRepoUpdate") {
            println!("{} -> {:?} {}", sent.url, sent.status, sent.error);
        }
    }
    let there = SpaceRef::new(&space).unwrap();
    let store = world.store(1);
    let account = store.account(&did).unwrap().unwrap();
    let wrote = store
        .space_head(&account, there)
        .unwrap()
        .unwrap()
        .rev
        .to_string();
    let store = world.store(0);
    let hosted = store.hosted_space(there).unwrap().unwrap();
    let mut known = None;
    store
        .space_writers(&hosted, None, &mut |one| {
            if one.did == did {
                known = Some(one.repo_rev.to_string());
            }
            true
        })
        .unwrap();
    let listed = world.command(1, &["spaces", "list", "s1.db"]).unwrap();
    println!("{listed}");
    (wrote, known, listed)
}

/// The host is off for the same five minutes: it hears of it once it is back.
#[test]
fn a_host_that_was_away_hears_of_it() {
    if outside("a_host_that_was_away_hears_of_it") {
        return;
    }
    let (wrote, known, _) = after(Trouble::Away);
    assert_eq!(known, Some(wrote));
}

/// The clock of the host is two minutes fast for five minutes.
#[test]
fn a_host_whose_clock_was_fast_hears_of_it() {
    if outside("a_host_whose_clock_was_fast_hears_of_it") {
        return;
    }
    let (wrote, known, _) = after(Trouble::Clock(0, 120));
    assert_eq!(
        known,
        Some(wrote),
        "the host never heard of what was written"
    );
}

/// The clock of the writer's server is two minutes slow.
#[test]
fn a_writer_whose_clock_was_slow_is_heard_of() {
    if outside("a_writer_whose_clock_was_slow_is_heard_of") {
        return;
    }
    let (wrote, known, _) = after(Trouble::Clock(1, -120));
    assert_eq!(
        known,
        Some(wrote),
        "the host never heard of what was written"
    );
}
