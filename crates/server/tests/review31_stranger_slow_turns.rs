//! Review of 5e56bf4. Apart from the PLC directory, everything that spaces
//! ask of other servers shares one small set of turns: `FOR_SPACES`, four of
//! them, with room for two more to wait. One per network at a time, and a
//! network may hold its turn for as long as a hundred seconds.
//!
//! So a stranger who runs a handful of slow servers, on a handful of
//! networks, holds every turn. While they do, this server can ask nobody
//! else: not the app that manages a space, not the own server of a member
//! whose identity is a did:web, not an address that a new listener wants
//! confirmed. A member of a managed space who asks for a credential meanwhile
//! is turned away with a 503, told that too much is being asked of other
//! servers, though the crowd is a stranger's and the member's own app is
//! what is shut out.
//!
//! Six slow askers fill the four turns and the two waiting places. The member
//! asks from a network of their own, finds no turn, and is refused.
//!
//! Tried against a real server over real connections, with the slow holders
//! spawned alongside. It turns on how many turns there are and how long one
//! network may hold them, not on this machine's speed: the holders are made
//! to take eight seconds each, and the member asks within that window.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_repo::token::base64url;
use solarpds_server::Told;
use space_support::oauth::{Reply, now, unique};
use space_support::syncer::Syncer;
use space_support::{Ill, Person, World, alg, start};
use std::time::Duration;

/// Asks for a credential in the name of `who`, for `space`, from `from`.
fn ask(home: &space_support::Server, ann: &Person, who: &Person, from: &str, space: &str) -> Reply {
    let claims = json!({
        "iss": who.did,
        "sub": space,
        "aud": format!("{}#atproto_pds", ann.did),
        "iat": now() + 2,
        "exp": now() + 62,
        "jti": unique(),
    });
    let header =
        json!({"typ": "atproto-space-delegation+jwt", "alg": alg(&who.key), "kid": "#atproto"});
    let text = format!(
        "{}.{}",
        base64url(header.to_string().as_bytes()),
        base64url(claims.to_string().as_bytes())
    );
    let token = format!("{text}.{}", base64url(&who.key.sign(text.as_bytes())));
    let input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
        "delegationToken": token,
    });
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {from}\r\n");
    home.ask(
        "POST",
        "com.atproto.space.authorizeSpaceSync",
        &headers,
        &input.to_string(),
    )
}

#[test]
fn a_members_app_is_heard_for_a_managed_space_while_strangers_hold_the_turns() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let home = start(&world, "home.test", &[&ann]);
    // A space left to an app, which lets Ben in.
    let document = json!({
        "id": "did:web:manager.test",
        "service": [{
            "id": "#access",
            "type": "SpaceManager",
            "serviceEndpoint": "https://manager.test",
        }],
    });
    world.put(
        "https://manager.test/.well-known/did.json",
        document.to_string(),
    );
    world.does(
        "https://manager.test/xrpc/com.atproto.managedspace.checkAccess",
        |_| Told {
            status: 200,
            retry_after: None,
            body: br#"{"read":true,"write":true}"#.to_vec(),
        },
    );
    let space = ann.space("managed");
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    });
    home.keep_space(&ann, &space, &policy, &[]);
    // Ben is heard while nobody holds the turns.
    assert_eq!(ask(&home, &ann, &ben, "203.0.113.9", &space).status, 200);

    // Six strangers, each on a network of their own, whose own servers take
    // their time. Looking any of them up holds a turn.
    let nowhere = ann.space("never");
    std::thread::scope(|scope| {
        for n in 0..6 {
            let host = format!("slow{n}.test");
            world.make(&host, Ill::Slow(Duration::from_secs(8)));
            let mut cat = Person::new(&format!("cat{n}"), &host);
            cat.did = format!("did:web:{host}");
            world.put(
                &format!("https://{host}/.well-known/did.json"),
                cat.document().to_string(),
            );
            let (home, ann, nowhere) = (&home, &ann, &nowhere);
            scope.spawn(move || {
                let _ = ask(home, ann, &cat, &format!("20.0.{n}.1"), nowhere);
            });
        }
        // They have claimed the turns by now.
        std::thread::sleep(Duration::from_millis(2000));
        // Ben, from his own network, asks for the managed space. His app is
        // not a stranger's, and the space is there and open to him.
        let reply = ask(&home, &ann, &ben, "203.0.113.9", &space);
        let again = reply.header("retry-after").map(str::to_owned);
        assert_eq!(
            reply.status,
            200,
            "Ben is shut out of his own space while strangers are looked up (retry-after {again:?}): {}",
            reply.text()
        );
    });
}
