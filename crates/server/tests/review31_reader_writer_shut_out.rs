//! Review 31, whoever is let in a little: one account that nobody lets in can
//! keep everybody who writes in a space managed by an app from being heard of
//! by its host, hour after hour.
//!
//! The host counts the notices of strangers together, 600 an hour for a space
//! and 3,000 for the whole server, and a stranger is whoever is not on the
//! space's list of members. A space that an app manages has no list, and nor
//! has anybody who writes where all may write. So those who write there every
//! day, whom the app has let in and whom the host has in its set of writers,
//! share one allowance with whoever the app would refuse, who can use it up.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_server::Told;
use solarpds_syntax::{SpaceRef, Tid};
use space_support::oauth::{Reply, now};
use space_support::{Person, Server, World, start};

/// The method a space's host is told with.
const UPDATE: &str = "com.atproto.space.notifyRepoUpdate";
/// Where the app is asked that manages the space.
const CHECK: &str = "https://manager.test/xrpc/com.atproto.managedspace.checkAccess";

/// Has the server of `who` say that their repo in `space` is at a revision of
/// `ago` seconds ago.
fn tell(home: &Server, authority: &Person, who: &Person, space: &str, ago: u64) -> Reply {
    let aud = format!("{}#atproto_pds", authority.did);
    let token = who.service_token(&aud, UPDATE, json!({}));
    let rev = Tid::from_parts((now() - ago) * 1_000_000, 1).unwrap();
    let body = json!({
        "space": space,
        "repo": who.did,
        "repoRev": rev.to_string(),
        "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
    });
    let headers = format!("Content-Type: application/json\r\n{token}");
    home.ask("POST", UPDATE, &headers, &body.to_string())
}

/// Who is in the set of writers of a space.
fn writers(home: &Server, space: &str) -> Vec<String> {
    let store = home.store();
    let space = store.hosted_space(SpaceRef::new(space).unwrap());
    let mut all = Vec::new();
    store
        .space_writers(&space.unwrap().unwrap(), None, &mut |writer| {
            all.push(writer.did);
            true
        })
        .unwrap();
    all
}

#[test]
fn one_whom_the_app_refuses_does_not_keep_out_those_who_write_there() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let (ben, mal) = (
        Person::new("ben", "away.test"),
        Person::new("mal", "bad.test"),
    );
    ben.publish(&world);
    mal.publish(&world);
    // The app lets Ben write, and nobody else.
    let document = json!({
        "id": "did:web:manager.test",
        "service": [{
            "id": "#access",
            "type": "SpaceManager",
            "serviceEndpoint": "https://manager.test",
        }],
    });
    let at = "https://manager.test/.well-known/did.json";
    world.put(at, document.to_string());
    let friend = ben.did.clone();
    world.does(CHECK, move |asked| Told {
        status: 200,
        retry_after: None,
        body: json!({"read": true, "write": asked.at.contains(&friend.replace(':', "%3A"))})
            .to_string()
            .into_bytes(),
    });
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    });
    let space = ann.space("managed");
    home.keep_space(&ann, &space, &policy, &[]);

    // Ben writes there, and the host knows him as one who does.
    let first = tell(&home, &ann, &ben, &space, 100);
    assert_eq!(first.status, 200, "{}", first.text());
    assert_eq!(writers(&home, &space), [ben.did.as_str()]);

    // Mal is never let in: the answer is that there is no such space, and once
    // the app has been asked often enough for one network, to come again later.
    for _ in 0..600 {
        let reply = tell(&home, &ann, &mal, &space, 50);
        assert!(matches!(reply.status, 400 | 429), "{}", reply.text());
    }
    assert_eq!(writers(&home, &space), [ben.did.as_str()]);

    // And Ben, who is let in, goes on being heard.
    let next = tell(&home, &ann, &ben, &space, 10);
    assert_eq!(
        next.status,
        200,
        "a writer of the space is told {} with Retry-After {:?}: {}",
        next.status,
        next.header("retry-after"),
        next.text()
    );
}

#[test]
fn two_who_name_spaces_that_are_not_there_do_not_keep_out_every_writer_of_the_server() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let zoe = Person::new("zoe", "home.test");
    let home = start(&world, "home.test", &[&ann, &zoe]);
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let bad = [
        Person::new("mal", "bad.test"),
        Person::new("moe", "bad.test"),
    ];
    bad.iter().for_each(|person| person.publish(&world));
    // Whoever likes may write in Ann's space, and Ben does.
    let space = ann.space("open");
    let policy = space_support::by_members(true, true);
    home.keep_space(&ann, &space, &policy, &[]);
    assert_eq!(tell(&home, &ann, &ben, &space, 100).status, 200);

    // Two others name five spaces of Zoe's, none of which is there.
    for n in 0..5 {
        let nowhere = zoe.space(&format!("nowhere{n}"));
        for m in 0..600 {
            let reply = tell(&home, &zoe, &bad[m % 2], &nowhere, 50);
            assert!(matches!(reply.status, 400 | 429), "{}", reply.text());
        }
    }

    let next = tell(&home, &ann, &ben, &space, 10);
    assert_eq!(
        next.status,
        200,
        "a writer of another space is told {} with Retry-After {:?}: {}",
        next.status,
        next.header("retry-after"),
        next.text()
    );
}
