//! What somebody can tell by how much they may send. Whoever may not write in
//! a space is to have no more room than a stranger has in one that never was:
//! else they learn by counting what every answer keeps from them.

use super::caller::tests::{Here, start};
use super::review32_leaks_forged::network;
use crate::oauth_support::{Reply, now};
use crate::space_support::syncer::base64;
use crate::space_support::{Person, World, by_members};
use serde_json::json;
use solarpds_space::Member;
use solarpds_store::space::Hosted;
use solarpds_syntax::{Did, SpaceRef, Tid};

/// Where word of a write goes.
const UPDATE: &str = "com.atproto.space.notifyRepoUpdate";

/// Tells of a write in a space.
fn tell(here: &Here, from: usize, who: &Person, space: &str) -> Reply {
    let token = who.service_token(space.split('/').nth(1).unwrap(), UPDATE, json!({}));
    let body = json!({
        "space": space,
        "repo": who.did,
        "repoRev": Tid::from_parts(now() * 1_000_000, 1).unwrap().to_string(),
        "data": {"$bytes": base64(&[7; 32]).trim_end_matches('=')},
    });
    let headers = format!("Content-Type: application/json\r\n{}{token}", network(from));
    here.server.ask("POST", UPDATE, &headers, &body.to_string())
}

/// A space as the store has it.
fn hosted(here: &Here, space: &str) -> Hosted {
    let store = here.server.store();
    store
        .hosted_space(SpaceRef::new(space).unwrap())
        .unwrap()
        .unwrap()
}

/// How often each of these is told that the space is not found, before they
/// are told to wait. More than a hundred times is as good as always.
fn times(here: &Here, who: &Person, space: &str) -> usize {
    for n in 0..100 {
        let reply = tell(here, 40, who, space);
        match reply.status {
            429 => return n,
            400 => assert_eq!(reply.error().1, "SpaceNotFound"),
            other => panic!("{other}: {}", reply.text()),
        }
    }
    100
}

/// Ben and Cat wrote in a space that was open to all. It is open no more, and
/// Cat is on its list as one who may do nothing. Each is told what somebody is
/// told of a space that never was, and as often.
#[test]
fn who_wrote_before_a_space_was_closed_to_them_has_no_more_room_than_a_stranger() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let here = start(&world, "home.test", &[&ann]);
    let [ben, cat, dan] = ["ben", "cat", "dan"].map(|name| {
        let person = Person::new(name, "away.test");
        person.publish(&world);
        person
    });
    let (space, never) = (ann.space("room"), ann.space("never"));
    here.server
        .keep_space(&ann, &space, &by_members(false, true), &[]);
    for who in [&ben, &cat] {
        assert_eq!(tell(&here, 1, who, &space).status, 200);
    }
    // As its keeper does it.
    let policy = by_members(false, false).to_string();
    let policy = solarpds_drisl::from_json(policy.as_bytes()).unwrap();
    let policy = solarpds_space::Policy::read(&policy).unwrap();
    here.server
        .store()
        .space_update(&hosted(&here, &space), &policy, now() * 1_000_000)
        .unwrap();
    let nothing = Member {
        read: false,
        write: false,
    };
    let listed = [(Did::new(&cat.did).unwrap(), nothing)];
    here.server
        .store()
        .space_members_put(&hosted(&here, &space), &listed, now() * 1_000_000)
        .unwrap();
    here.memory.skip_ms(3_601_000);
    let mut seen = Vec::new();
    for who in [&ben, &cat, &dan] {
        let of_space = times(&here, who, &space);
        here.memory.skip_ms(3_601_000);
        let of_never = times(&here, who, &never);
        here.memory.skip_ms(3_601_000);
        seen.push((of_space, of_never));
    }
    // Once they are taken out of its writers it is so.
    let store = here.server.store();
    for who in [&ben, &cat] {
        let did = Did::new(&who.did).unwrap();
        store
            .space_writer_remove(&hosted(&here, &space), did, now() * 1_000_000)
            .unwrap();
        assert_eq!(times(&here, who, &space), 60);
        here.memory.skip_ms(3_601_000);
    }
    assert_eq!(
        seen,
        [(60, 60); 3],
        "Ben who wrote, Cat who wrote and is listed, and Dan who never did: how often each is \
         answered about the space that is here, and about one that never was"
    );
}
