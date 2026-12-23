//! What somebody elsewhere writes in a space while its owner is moving to this
//! server, in the seconds between the last look at the old server and the end
//! of the move. The old server takes word of it, so it is never said again,
//! and the new one never hears of it: it copied who writes in the space before
//! that. Those who read the space do not get what was written, until the same
//! person writes there again.
//!
//! The real `move-in` and three real servers. The test only waits for the
//! right moment.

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

use review32_chaos::{NOTE, Template, World, be_a_server, host, outside, own_clock};
use serde_json::json;
use solarpds_syntax::SpaceRef;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The process that is one of the servers.
#[test]
fn a_server() {
    be_a_server();
}

/// Moves the owner of a space from the second server to the first, while
/// somebody on the third writes there for the first time, right after the
/// method given is asked of the old server. Returns at what revision their
/// repo is, and at which it is known where the space is now.
fn while_asked_for(method: &'static str) -> (String, Option<String>) {
    let template = Template::new();
    let loud = std::env::var_os("CHAOS_LOUD").is_some();
    let mut world = World::new(&template, own_clock(), 1, loud);
    let at = |world: &World, n: usize| world.people.iter().position(|one| one.home == n).unwrap();
    let (owner, writer) = (at(&world, 1), at(&world, 2));
    world.sign_in(owner).unwrap();
    world.sign_in(writer).unwrap();
    let made = world.post(
        owner,
        "space.createSpace",
        &json!({"spaceType": "com.example.room", "skey": "open", "policy": {
            "$type": "com.atproto.memberspace.policy", "publicRead": true, "publicWrite": true,
            "publishMembers": false, "publishPolicy": true,
        }}),
    );
    let space = made.unwrap().json()["space"].as_str().unwrap().to_owned();
    world.quiet();

    let door = world.door(owner);
    world.move_in(owner, 0, &door, false).unwrap();
    let did = world.people[writer].did.clone();
    let (client, tokens) = world.people[writer].login.take().unwrap();
    let net = Arc::clone(&world.net);
    let body = json!({"space": space, "repo": did, "collection": NOTE, "rkey": "one",
        "record": {"$type": NOTE, "text": "is anybody there?"}});
    let mut wrote = false;
    door.twist(move |req| {
        if req.nsid == method && !wrote {
            wrote = true;
            let path = "/xrpc/com.atproto.space.putRecord";
            let url = format!("https://{}{path}", host(2));
            let once = || {
                let proof = client.proof("POST", &url, Some(&tokens.access), json!({}));
                let headers = format!(
                    "DPoP: {proof}\r\nAuthorization: DPoP {}\r\nContent-Type: application/json\r\n",
                    tokens.access
                );
                let body = body.to_string();
                let said = net.ask_server(2, 77, "POST", path, &headers, body.as_bytes());
                client.heed(said.unwrap())
            };
            let mut said = once();
            if said.error().1 == "use_dpop_nonce" {
                said = once();
            }
            assert_eq!(said.status, 200, "{}", said.text());
            // Until the old server has said that it took word of it.
            let began = Instant::now();
            let taken = || {
                net.state()
                    .sent
                    .iter()
                    .any(|one| one.url.ends_with("notifyRepoUpdate") && one.status == Some(200))
            };
            while !taken() {
                assert!(began.elapsed() < Duration::from_secs(10), "it was not told");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        None
    });
    let said = world.move_in(owner, 0, &door, true).unwrap();
    println!("{said}");
    assert_eq!(world.people[owner].home, 0);

    for _ in 0..14 * 6 {
        world.quiet();
        world.pass(Duration::from_secs(4 * 3600));
    }
    world.quiet();
    for sent in &world.net.state().sent {
        if sent.url.ends_with("notifyRepoUpdate") {
            println!(
                "s{} {} -> {:?} {}",
                sent.by, sent.url, sent.status, sent.error
            );
        }
    }
    let there = SpaceRef::new(&space).unwrap();
    let store = world.store(2);
    let account = store.account(&did).unwrap().unwrap();
    let wrote = store.space_head(&account, there).unwrap().unwrap();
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
    (wrote.rev.to_string(), known)
}

/// Before who writes there is copied, it comes along.
#[test]
fn who_wrote_before_the_last_look_comes_along() {
    if outside("who_wrote_before_the_last_look_comes_along") {
        return;
    }
    let (wrote, known) = while_asked_for("com.atproto.sync.getLatestCommit");
    assert_eq!(known, Some(wrote));
}

/// While the old server signs the operation, it does not.
#[test]
fn who_wrote_after_the_last_look_is_heard_of_too() {
    if outside("who_wrote_after_the_last_look_is_heard_of_too") {
        return;
    }
    let (wrote, known) = while_asked_for("com.atproto.identity.signPlcOperation");
    assert_eq!(
        known,
        Some(wrote),
        "the new server never heard of what was written"
    );
}
