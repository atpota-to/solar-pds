//! Review 31, whoever is let in a little: a stranger with 128 DIDs and one
//! address on the internet can keep everybody from being given a credential,
//! for every space there is on the server, for as long as they go on.
//!
//! A delegation token is good once, so the server remembers each that was
//! used, 4,096 at most, until it ends, which its maker may put ten minutes
//! off. It is remembered before the space is looked at: whoever made it need
//! have nothing to do with the space, which need not be there. When the list
//! is full, somebody who has more than 32 on it makes way, and when nobody
//! has, whoever comes is refused. 128 DIDs with 32 tokens each, one request
//! for each in ten minutes, are that. A credential lasts ten minutes, so then
//! nobody can read any space of this server's any more.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use space_support::oauth::{Reply, now, sign, unique};
use space_support::syncer::Syncer;
use space_support::{Person, Server, World, alg, by_members, start};
use std::time::Duration;

/// Asks for a credential from this address, with a delegation token of
/// `from`'s that ends in `lasts` seconds.
fn ask(home: &Server, at: &str, from: &Person, space: &str, lasts: u64) -> Reply {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": from.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now(),
        "exp": now() + lasts,
        "jti": unique(),
    });
    let header = json!({
        "typ": "atproto-space-delegation+jwt",
        "alg": alg(&from.key),
        "kid": "#atproto",
    });
    let input = json!({
        "space": space,
        "credentialKey": Syncer::new(1).credential_key(),
        "delegationToken": sign(&from.key, &header, &claims),
    });
    home.ask(
        "POST",
        "com.atproto.space.authorizeSpaceSync",
        &format!("Content-Type: application/json\r\nX-Forwarded-For: {at}\r\n"),
        &input.to_string(),
    )
}

#[test]
fn a_stranger_does_not_keep_the_members_of_every_space_from_reading() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let space = ann.space("ours");
    home.keep_space(
        &ann,
        &space,
        &by_members(false, false),
        &[(&ben, true, true)],
    );
    // A token of the second in which a server started may have been used
    // before.
    std::thread::sleep(Duration::from_millis(2100));
    let first = ask(&home, "20.0.0.1", &ben, &space, 60);
    assert_eq!(first.status, 200, "{}", first.text());

    // All of these come from one address, and name a space that is not there.
    let nowhere = ann.space("nowhere");
    for n in 0..128 {
        let nobody = Person::new(&format!("nobody{n}"), "bad.test");
        nobody.publish(&world);
        for _ in 0..32 {
            let reply = ask(&home, "66.6.6.6", &nobody, &nowhere, 600);
            assert!(matches!(reply.status, 400 | 429), "{}", reply.text());
        }
    }

    // Ben is a member of a space that is there, and his app is at another
    // address.
    let next = ask(&home, "20.0.0.1", &ben, &space, 60);
    assert_eq!(
        next.status,
        200,
        "a member is told {} with Retry-After {:?}: {}",
        next.status,
        next.header("retry-after"),
        next.text()
    );
}
