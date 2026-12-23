//! Review of 5e56bf4. A space keeps 64 services that are told of its changes,
//! four for each account that sent one and 48 for all that came with no
//! account's word. While all of them are live nobody else is taken, and
//! whoever asks for a credential and to be told is given neither.
//!
//! In a space that anybody may read, anybody may be told of its changes. A
//! stranger with sixteen DIDs has all 64 places, with one address that says
//! yes to all of them, and keeps them by asking again within the ten minutes
//! that each lasts. No place is kept for those on the list of members, nor
//! for the authority herself. The library that apps read spaces with sends its
//! registration with every request for a credential, and has no other way to
//! one: a member's app that keeps up with the space by being told reads
//! nothing of it any more, for as long as the stranger likes. The reference
//! has no such bound.
//!
//! The control: the member is taken while the stranger has one place less.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::{Value, json};
use solarpds_server::Told;
use space_support::oauth::{Reply, now, sign, unique};
use space_support::syncer::Syncer;
use space_support::{Person, Server, World, alg, by_members, start};

/// A token by which `from` sends whoever has it to read `space`. It is from
/// two seconds hence, since one from the second a server started in may have
/// been used before.
fn sent(from: &Person, space: &str) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": from.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 62,
        "jti": unique(),
    });
    let header = json!({
        "typ": "atproto-space-delegation+jwt",
        "alg": alg(&from.key),
        "kid": "#atproto",
    });
    sign(&from.key, &header, &claims)
}

/// Asks for a credential in the name of `from`, and that `at` is told of
/// changes, from this address.
fn ask(server: &Server, from: &Person, space: &str, at: &str, address: &str) -> Reply {
    let input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
        "delegationToken": sent(from, space),
        "notify": {"endpoint": at, "token": unique()},
    });
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {address}\r\n");
    let method = "com.atproto.space.authorizeSpaceSync";
    server.ask("POST", method, &headers, &input.to_string())
}

/// What an address says that wants to be told of anything.
fn yes(world: &World, host: &str) {
    let at = format!("https://{host}/xrpc/com.atproto.space.confirmRegistration");
    world.does(&at, |asked| Told {
        status: 200,
        retry_after: None,
        body: json!({"challenge": asked.json["challenge"]})
            .to_string()
            .into_bytes(),
    });
}

/// What a member's app is answered when a stranger has this many places.
fn member_after(places: usize) -> Reply {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let space = ann.space("open");
    let policy: Value = by_members(true, false);
    server.keep_space(&ann, &space, &policy, &[(&ben, true, true)]);
    yes(&world, "crowd.test");
    yes(&world, "reader.test");

    let strangers: Vec<Person> = (0..16)
        .map(|n| Person::new(&format!("stranger{n}"), "crowd.test"))
        .collect();
    for stranger in &strangers {
        stranger.publish(&world);
    }
    for n in 0..places {
        let from = &strangers[n / 4];
        // Thirty in five minutes from one address, so eleven minutes from one
        // alone. Three are quicker, and enough.
        let address = format!("20.0.{}.1", n % 3);
        let reply = ask(&server, from, &space, "https://crowd.test", &address);
        assert_eq!(reply.status, 200, "{n}: {}", reply.text());
    }
    ask(&server, &ben, &space, "https://reader.test", "203.0.113.9")
}

#[test]
fn a_members_app_is_told_of_changes_in_a_space_that_strangers_listen_to() {
    let reply = member_after(64);
    assert_eq!(reply.status, 200, "{}", reply.text());
}

/// The control.
#[test]
fn a_members_app_is_told_of_changes_while_there_is_a_place_left() {
    let reply = member_after(63);
    assert_eq!(reply.status, 200, "{}", reply.text());
}
