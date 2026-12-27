//! An app that says who it is: with a key of its document that is another
//! app's, or that is no use, and while a stranger has this server believe that
//! the app's document cannot be had.

use super::caller::tests::{Here, start};
use super::sync::tests::{app, attested, authorize_from, sent};
use crate::oauth::{Errand, clients};
use crate::oauth_support::{Client, Reply, form, jwk};
use crate::space_support::{Ill, Person, World, by_members, send, until};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// Ann, who keeps a space, and Ben, who may read it.
struct Cast {
    world: Arc<World>,
    here: Here,
    ben: Person,
    space: String,
    never: String,
}

/// Starts it all. Two apps are named by the space, and no other may read it.
fn cast(apps: &[&str]) -> Cast {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let here = start(&world, "home.test", &[&ann]);
    let space = ann.space("room");
    let mut policy = by_members(false, false);
    if !apps.is_empty() {
        policy["allowedApps"] = json!(apps);
    }
    here.server
        .keep_space(&ann, &space, &policy, &[(&ben, true, true)]);
    Cast {
        world,
        here,
        ben,
        space,
        never: ann.space("never"),
    }
}

impl Cast {
    /// Asks for a credential as Ben, with this attestation.
    fn ask(&self, from: usize, attestation: &str) -> Reply {
        let input = json!({
            "delegationToken": sent(&self.ben, &self.space, json!({})),
            "clientAttestation": attestation,
        });
        authorize_from(&self.here, from, &self.space, input)
    }

    /// Begins to sign somebody in to an app, from this network.
    fn begin(&self, from: usize, app: &Client) -> Reply {
        let challenge = "c".repeat(43);
        let fields = [
            ("client_id", app.id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", app.redirect_uri.as_str()),
            ("scope", "atproto"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ];
        let headers = format!(
            "X-Forwarded-For: 20.0.{from}.1\r\nContent-Type: application/x-www-form-urlencoded\r\n"
        );
        let server = &self.here.server;
        send(
            server.address,
            &server.host,
            "POST",
            "/oauth/par",
            &headers,
            &form(&fields),
        )
    }
}

/// An app that signs in without a key, at this name.
fn keyless(world: &World, host: &str, more: &Value) -> Client {
    let mut app = Client::public(3);
    app.id = format!("https://{host}/client.json");
    app.redirect_uri = format!("https://{host}/callback");
    let mut document = app.document("atproto");
    crate::space_support::put_over(&mut document, more.clone());
    world.put(&app.id, document.to_string());
    app
}

/// A stranger with a server of their own, which takes nearly all the time
/// there is to say who they are, asks to be let in as an app that is not
/// theirs. The app's document has no time left to come. That is not the app's
/// fault, and nobody else is to be refused for it: not a member who comes with
/// that app, nor whoever wants to sign in to it.
#[test]
fn a_stranger_with_a_slow_server_does_not_have_an_app_refused_to_everyone() {
    let cast = cast(&[]);
    let app = app(&cast.world, "app.example.com", 5);
    let open = keyless(&cast.world, "open.example.com", &json!({}));
    for host in ["app.example.com", "open.example.com"] {
        cast.world.make(host, Ill::Slow(Duration::from_millis(500)));
    }
    let mut slow = Person::new("slow", "slow.test");
    slow.did = "did:web:slow.test".into();
    let document = slow.document().to_string();
    cast.world
        .does("https://slow.test/.well-known/did.json", move |_| {
            std::thread::sleep(Duration::from_millis(19_700));
            super::sync::tests::says(200, &document)
        });
    std::thread::scope(|scope| {
        for (n, named) in [&app, &open].into_iter().enumerate() {
            // Signed by the stranger, in the app's name.
            let mut forged = Client::keyed(77);
            forged.id = named.id.clone();
            let (cast, slow) = (&cast, &slow);
            scope.spawn(move || {
                let input = json!({
                    "delegationToken": sent(slow, &cast.never, json!({})),
                    "clientAttestation": attested(&forged, &cast.never, json!({})),
                });
                authorize_from(&cast.here, 50 + n, &cast.never, input)
            });
        }
    });
    // Now both servers are as quick as they ever were, and nobody is in the
    // way.
    until("a turn is still held", || {
        cast.world.count_asked("https://slow.test") == 2
    });
    let member = cast.ask(1, &attested(&app, &cast.space, json!({})));
    let signs_in = cast.begin(2, &open);
    cast.here.memory.skip_ms(41_000);
    let later = cast.ask(1, &attested(&app, &cast.space, json!({})));
    assert_eq!(later.status, 200, "{}", later.text());
    assert_eq!(
        (member.status, signs_in.status),
        (200, 201),
        "a member: {}\nsomebody who signs in: {}",
        member.text(),
        signs_in.text()
    );
}

/// An app that signs in without a key is known by a key in its document, and
/// by no other: not by that of another app, nor by its own in the name of
/// another, nor with the key under another name.
#[test]
fn a_key_tells_of_the_app_whose_document_has_it_and_of_no_other() {
    let ids = ["one", "two"].map(|name| format!("https://{name}.example.com/client.json"));
    let cast = cast(&[&ids[0], &ids[1]]);
    let keys = [21, 22, 23].map(|seed| Client::keyed(seed).signs.unwrap().1);
    // Each is `k1` where it is alone, and has a name of its own beside others.
    let set = |which: &[(usize, &str)]| {
        let all: Vec<Value> = which
            .iter()
            .map(|(n, kid)| {
                let mut jwk = jwk(&keys[*n]);
                jwk["kid"] = json!(kid);
                jwk
            })
            .collect();
        json!({"jwks": {"keys": all}})
    };
    const NAMES: [&str; 3] = ["k1", "k2", "k3"];
    keyless(&cast.world, "one.example.com", &set(&[(0, "k1")]));
    keyless(&cast.world, "two.example.com", &set(&[(1, "k1")]));
    let all = [(0, "k1"), (1, "k2"), (2, "k3")];
    keyless(&cast.world, "three.example.com", &set(&all));
    let mut from = 0;
    let mut ask = |id: &str, key: usize, kid: &str, more: Value| {
        from += 1;
        cast.here.memory.skip_ms(61_000);
        let mut signer = Client::keyed([21, 22, 23][key]);
        signer.signs.as_mut().unwrap().0 = kid.to_owned();
        signer.id = id.to_owned();
        let reply = cast.ask(from, &attested(&signer, &cast.space, more));
        (reply.status, reply.error().1)
    };
    let no = || (400, "InvalidClientAttestation".to_owned());
    for (at, id) in ids.iter().enumerate() {
        for key in 0..3 {
            let got = ask(id, key, "k1", json!({}));
            if at == key {
                assert_eq!(got.0, 200, "{id} {key}");
            } else {
                assert_eq!(got, no(), "{id} {key}");
            }
        }
    }
    // An app that lists the keys of others is that app, and no more.
    let three = "https://three.example.com/client.json";
    for (key, its) in NAMES.into_iter().enumerate() {
        for kid in NAMES {
            let got = ask(three, key, kid, json!({}));
            if kid == its {
                assert_eq!(got, (400, "AppNotAuthorized".into()), "{key}");
            } else {
                assert_eq!(got, no(), "{key} {kid}");
            }
        }
    }
    // Said to be from one, for another, or the other way round.
    assert_eq!(ask(three, 0, "k1", json!({"sub": ids[0]})), no());
    assert_eq!(ask(&ids[0], 1, "k1", json!({"sub": ids[1]})), no());
    // One under development has no document, and so no key.
    assert_eq!(ask("http://localhost", 0, "k1", json!({})), no());
}

/// Whoever signs in to an app without a key is asked for none, and learns
/// nothing by bringing one. A key it lists for its word to spaces is as good
/// for signing in as none at all.
#[test]
fn a_key_for_spaces_is_no_key_to_sign_in_with() {
    let cast = cast(&[]);
    let keys = Client::keyed(21);
    let (kid, key) = keys.signs.as_ref().unwrap();
    let mut listed = jwk(key);
    listed["kid"] = json!(kid);
    let with = keyless(
        &cast.world,
        "with.example.com",
        &json!({"jwks": {"keys": [listed]}}),
    );
    let without = keyless(&cast.world, "without.example.com", &json!({}));
    let of = |app: &Client| {
        let reply = cast.begin(1, app);
        (reply.status, reply.error().1)
    };
    assert_eq!(of(&with).0, 201);
    assert_eq!(of(&with), of(&without));
    for (app, listed) in [(&with, 1), (&without, 0)] {
        let mut errand = Errand::for_spaces(&cast.here.memory, None);
        let kept = clients::find(&mut errand, &app.id, u64::MAX).unwrap().app;
        assert!(kept.keys.is_none());
        assert_eq!(kept.attests_with.len(), listed);
    }
}
