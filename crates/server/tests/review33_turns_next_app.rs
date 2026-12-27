//! Third review, of the mend f8bb5f6. One app that manages spaces hangs, and
//! those who write in its spaces go on asking. No one app has the last turn, nor
//! the last place to wait in. This looks at what the next app has then: how many
//! are heard of five who write at the same moment in a space of its own.
//!
//! Two are: one has the turn that is left and one the place to wait in. The
//! others are told 503 and have to come again. Before f8bb5f6 there were three,
//! since all who ask here are at one network, which had less in all then.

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
use solarpds_syntax::Tid;
use space_support::oauth::{Reply, now, unique};
use space_support::syncer::Syncer;
use space_support::{Ill, Person, Server, World, alg, start, until};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// Where an app is asked, after its name.
const CHECK: &str = "xrpc/com.atproto.managedspace.checkAccess";

/// Says that something is over, also when a test fails before its end.
struct Ends<'a>(&'a AtomicBool);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A space of Ann's that the app at `host` manages, which lets everybody in and
/// takes a fifth of a second to say so.
fn managed(world: &World, home: &Server, ann: &Person, host: &str) -> String {
    let document = json!({
        "id": format!("did:web:{host}"),
        "service": [{
            "id": "#access",
            "type": "SpaceManager",
            "serviceEndpoint": format!("https://{host}"),
        }],
    });
    let at = format!("https://{host}/.well-known/did.json");
    world.put(&at, document.to_string());
    world.does(&format!("https://{host}/{CHECK}"), |_| {
        std::thread::sleep(Duration::from_millis(200));
        Told {
            status: 200,
            retry_after: None,
            body: br#"{"read":true,"write":true}"#.to_vec(),
        }
    });
    let space = ann.space(host.split('.').next().unwrap());
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": format!("did:web:{host}#access"),
    });
    home.keep_space(ann, &space, &policy, &[]);
    space
}

/// Asks for a credential for `who`.
fn authorize(home: &Server, who: &Person, space: &str) -> Reply {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": who.did, "sub": space, "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2, "exp": now() + 302, "jti": unique(),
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
    let headers = "Content-Type: application/json\r\nX-Forwarded-For: 20.0.0.1\r\n";
    let method = "com.atproto.space.authorizeSpaceSync";
    home.ask("POST", method, headers, &input.to_string())
}

/// Sends word that a repo of `who` in a space has changed.
fn tell(home: &Server, who: &Person, space: &str) -> Reply {
    const METHOD: &str = "com.atproto.space.notifyRepoUpdate";
    static CLOCK: AtomicUsize = AtomicUsize::new(1);
    let authority = space.split('/').nth(1).unwrap();
    let token = who.service_token(authority, METHOD, json!({}));
    let micros = now() * 1_000_000 + CLOCK.fetch_add(1, Ordering::SeqCst) as u64;
    let body = json!({
        "space": space,
        "repo": who.did,
        "repoRev": Tid::from_parts(micros, 1).unwrap().to_string(),
        "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
    });
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: 20.0.0.1\r\n{token}");
    home.ask("POST", METHOD, &headers, &body.to_string())
}

#[test]
fn two_of_five_who_write_at_once_are_heard_while_the_app_of_another_space_hangs() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let person = |n: usize| {
        let person = Person::new(&format!("one{n}"), "away.test");
        person.publish(&world);
        person
    };
    let there: Vec<Person> = (0..6).map(person).collect();
    let five: Vec<Person> = (6..11).map(person).collect();
    let [hangs, well] = ["hangs.test", "well.test"].map(|host| managed(&world, &home, &ann, host));
    for who in &there {
        assert_eq!(tell(&home, who, &hangs).status, 200);
    }
    for who in &five {
        assert_eq!(tell(&home, who, &well).status, 200);
    }
    world.make("hangs.test", Ill::Slow(Duration::from_secs(12)));
    let over = AtomicBool::new(false);
    world.asked();
    let rounds = std::thread::scope(|scope| {
        let _over = Ends(&over);
        for hand in 0..30 {
            let (home, over, space, who) = (&home, &over, &hangs, &there[hand % 6]);
            scope.spawn(move || {
                while !over.load(Ordering::SeqCst) {
                    assert_ne!(authorize(home, who, space).status, 200);
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
        }
        until("the app is not asked", || {
            world.count_asked("https://hangs.test/") >= 3
        });
        std::thread::sleep(Duration::from_millis(700));
        [(); 4].map(|()| {
            let all: Vec<_> = five
                .iter()
                .map(|who| {
                    let (home, well) = (&home, &well);
                    scope.spawn(move || tell(home, who, well).status)
                })
                .collect();
            let all: Vec<u16> = all.into_iter().map(|one| one.join().unwrap()).collect();
            all.into_iter().filter(|status| *status == 200).count()
        })
    });
    assert!(rounds.iter().all(|heard| *heard >= 2), "{rounds:?}");
}
