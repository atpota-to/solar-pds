//! Second review, of the mends up to 8df2cce. A token is used up only once it
//! has let somebody in, and those used are in two lists, one for whoever is
//! known in the space and one for everybody else. Nothing here was found to be
//! wrong. What is held:
//!
//! - of one token on many connections at the same moment, with an address that
//!   is to be told of changes, one lets in, and there is one registration;
//! - a token stays used when whoever it is of comes to be known in between, or
//!   stops being so, and when they are put on the list again;
//! - one that was refused while they were off the list is good once when they
//!   are on it again.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::{Value, json};
use solarpds_server::Told;
use solarpds_space::Member;
use solarpds_syntax::{Did, SpaceRef};
use space_support::oauth::{Reply, now, sign, unique};
use space_support::syncer::Syncer;
use space_support::{Person, Server, World, alg, by_members, start};
use std::sync::Barrier;

/// A token by which `from` sends whoever has it to read `space`.
fn sent(from: &Person, space: &str) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": from.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 302,
        "jti": unique(),
    });
    let header = json!({
        "typ": "atproto-space-delegation+jwt",
        "alg": alg(&from.key),
        "kid": "#atproto",
    });
    sign(&from.key, &header, &claims)
}

/// Shows a token to the host of a space, with this besides.
fn show(server: &Server, space: &str, token: &str, more: Value) -> Reply {
    let mut input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
        "delegationToken": token,
    });
    space_support::put_over(&mut input, more);
    let headers = "Content-Type: application/json\r\nX-Forwarded-For: 203.0.113.9\r\n";
    let method = "com.atproto.space.authorizeSpaceSync";
    server.ask("POST", method, headers, &input.to_string())
}

/// Puts somebody on the list of a space, to read and write, or takes them off.
fn list(server: &Server, space: &str, who: &Person, is_on: bool) {
    let store = server.store();
    let hosted = store.hosted_space(SpaceRef::new(space).unwrap());
    let hosted = hosted.unwrap().unwrap();
    let who = Did::new(&who.did).unwrap();
    let at = now() * 1_000_000;
    let both = Member {
        read: true,
        write: true,
    };
    if is_on {
        store.space_members_put(&hosted, &[(who, both)], at)
    } else {
        store.space_members_remove(&hosted, &[who], at)
    }
    .unwrap();
}

#[test]
fn of_one_token_on_many_connections_one_lets_in_and_registers() {
    let world = World::new();
    let [ann, ben] =
        [("ann", "home.test"), ("ben", "away.test")].map(|(name, host)| Person::new(name, host));
    ben.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let space = ann.space("room");
    let policy = by_members(false, false);
    server.keep_space(&ann, &space, &policy, &[(&ben, true, true)]);
    let confirm = "https://reader.test/xrpc/com.atproto.space.confirmRegistration";
    world.does(confirm, |asked| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        Told {
            status: 200,
            retry_after: None,
            body: json!({"challenge": asked.json["challenge"]})
                .to_string()
                .into_bytes(),
        }
    });
    let mut let_in = 0;
    for round in 1..=10 {
        let token = sent(&ben, &space);
        let notify = json!({"notify": {"endpoint": "https://reader.test", "token": "secret"}});
        let together = Barrier::new(3);
        let answers: Vec<Reply> = std::thread::scope(|scope| {
            let all: Vec<_> = (0..3)
                .map(|_| {
                    scope.spawn(|| {
                        together.wait();
                        show(&server, &space, &token, notify.clone())
                    })
                })
                .collect();
            all.into_iter().map(|one| one.join().unwrap()).collect()
        });
        let good = answers.iter().filter(|reply| reply.status == 200).count();
        assert_eq!(good, 1, "round {round}");
        for reply in answers.iter().filter(|reply| reply.status == 400) {
            assert_eq!(reply.error().1, "InvalidDelegationToken");
        }
        let_in += good;
        let listeners = server.store().space_listeners(&space, now() * 1_000_000);
        assert_eq!(listeners.unwrap().len(), 1, "round {round}");
    }
    assert_eq!(let_in, 10);
}

#[test]
fn a_token_is_good_once_whatever_becomes_of_whose_it_is() {
    let world = World::new();
    let [ann, ben] =
        [("ann", "home.test"), ("ben", "away.test")].map(|(name, host)| Person::new(name, host));
    ben.publish(&world);
    let server = start(&world, "home.test", &[&ann]);
    let [open, closed] = ["open", "closed"].map(|name| ann.space(name));
    server.keep_space(&ann, &open, &by_members(true, false), &[]);
    server.keep_space(&ann, &closed, &by_members(false, false), &[]);
    let again = |space: &str, token: &str| {
        let reply = show(&server, space, token, json!({}));
        assert_eq!(reply.error(), (400, "InvalidDelegationToken".into()));
    };
    // Used by a stranger, who is then put on the list and taken off.
    let token = sent(&ben, &open);
    assert_eq!(show(&server, &open, &token, json!({})).status, 200);
    for is_on in [true, false, true] {
        again(&open, &token);
        list(&server, &open, &ben, is_on);
        again(&open, &token);
    }
    // Used by somebody on the list, who is then taken off it.
    let token = sent(&ben, &open);
    assert_eq!(show(&server, &open, &token, json!({})).status, 200);
    for is_on in [false, true] {
        list(&server, &open, &ben, is_on);
        again(&open, &token);
    }
    // Refused while off the list, as often as it is shown, and then good once.
    let token = sent(&ben, &closed);
    for _ in 0..3 {
        let refused = show(&server, &closed, &token, json!({}));
        assert_eq!(refused.error(), (400, "SpaceNotFound".into()));
    }
    list(&server, &closed, &ben, true);
    assert_eq!(show(&server, &closed, &token, json!({})).status, 200);
    again(&closed, &token);
}
