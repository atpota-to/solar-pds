//! Review of 5e56bf4. A delegation token is good once, so those used are
//! remembered until they end: 4,096 of all accounts together. When there is
//! no more room, the oldest of whoever has the most goes, but only if they
//! have more than 32. So 128 accounts with 32 tokens each fill it, nobody has
//! more than 32, and from then on every request for a credential that brings
//! a token is answered with 429, whoever it is from.
//!
//! It takes no leave to do that. A token is used up before anybody looks
//! whether whoever sent it may read the space, or whether there is one: the
//! strangers here name a space that never was. The accounts are DIDs, which
//! the directory gives to anybody. All of it comes from one address, and
//! 4,096 requests every ten minutes, seven a second, keep it so.
//!
//! What it stops: a credential lasts ten minutes, and whoever reads a space
//! kept here by one asks for the next with a token. So ten minutes later no
//! member's app reads any of them, but for those that anybody may read. The
//! control: a member's token is taken when the strangers have sent one less.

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

/// The strangers' accounts.
const ACCOUNTS: usize = 128;
/// How many tokens each of them sends.
const TOKENS: usize = 32;

/// A token by which `from` sends whoever has it to read `space`, good for
/// ten minutes, the longest that is taken. It is from two seconds hence,
/// since one from the second a server started in may have been used before.
fn sent(from: &Person, space: &str) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": from.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 600,
        "jti": unique(),
    });
    let header = json!({
        "typ": "atproto-space-delegation+jwt",
        "alg": alg(&from.key),
        "kid": "#atproto",
    });
    sign(&from.key, &header, &claims)
}

/// Brings a token of `from` for `space` to its host, from this address.
fn ask(server: &Server, from: &Person, space: &str, address: &str) -> Reply {
    let input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
        "delegationToken": sent(from, space),
    });
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {address}\r\n");
    let method = "com.atproto.space.authorizeSpaceSync";
    server.ask("POST", method, &headers, &input.to_string())
}

/// What a member of a space is answered once strangers have sent this many
/// tokens, all of them for a space that never was.
fn member_after(tokens: usize) -> Reply {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let space = ann.space("members");
    server.keep_space(
        &ann,
        &space,
        &by_members(false, false),
        &[(&ben, true, true)],
    );

    let nowhere = ann.space("never");
    let strangers: Vec<Person> = (0..ACCOUNTS)
        .map(|n| Person::new(&format!("stranger{n}"), "crowd.test"))
        .collect();
    for stranger in &strangers {
        stranger.publish(&world);
    }
    let (server, nowhere) = (&server, nowhere.as_str());
    std::thread::scope(|scope| {
        for part in 0..4 {
            let strangers = &strangers;
            scope.spawn(move || {
                for n in (part..tokens).step_by(4) {
                    let from = &strangers[n % ACCOUNTS];
                    let reply = ask(server, from, nowhere, "20.0.0.1");
                    assert_eq!(reply.error(), (400, "SpaceNotFound".into()), "{n}");
                }
            });
        }
    });
    ask(server, &ben, &space, "203.0.113.9")
}

#[test]
fn a_member_is_given_a_credential_after_a_crowd_of_strangers_who_may_do_nothing() {
    let reply = member_after(ACCOUNTS * TOKENS);
    assert_eq!(
        reply.status,
        200,
        "{:?} {}",
        reply.header("retry-after"),
        reply.text()
    );
}

/// The control.
#[test]
fn a_member_is_given_a_credential_while_there_is_room_for_one_more_token() {
    let reply = member_after(ACCOUNTS * TOKENS - 1);
    assert_eq!(reply.status, 200, "{}", reply.text());
}
