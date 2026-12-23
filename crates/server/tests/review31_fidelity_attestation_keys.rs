//! An app's word for who it is, a client attestation, is checked as proposal
//! 0016 says: its `iss` is looked up as the app's document, the keys the
//! document publishes are had from `jwks` or `jwks_uri`, and the signature is
//! checked with the one that `kid` names. How the app signs in at a token
//! endpoint is not asked for there: an app that people sign in to in a browser
//! or on a telephone, without a key, can have a service of its own that has
//! one and reads spaces. The reference lets such an app in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::{Value, json};
use space_support::oauth::{Client, now, sign, unique};
use space_support::syncer::Syncer;
use space_support::{Person, World, by_members, start};

/// An app with a key, whose document is what `change` makes of a common one.
fn app(world: &World, host: &str, seed: u8, change: impl Fn(&mut Value)) -> Client {
    let mut app = Client::keyed(seed);
    app.id = format!("https://{host}/client.json");
    app.redirect_uri = format!("https://{host}/callback");
    let mut document = app.document("atproto");
    change(&mut document);
    world.put(&app.id, document.to_string());
    app
}

/// The app's word for who it is, to the authority of a space. It was made in
/// two seconds' time, since one from the second in which a server started may
/// have been used before.
fn attested(app: &Client, authority: &Person) -> String {
    let (kid, key) = app.signs.as_ref().unwrap();
    let header = json!({"typ": "atproto-client-attestation+jwt", "alg": "ES256", "kid": kid});
    let claims = json!({
        "iss": app.id,
        "sub": app.id,
        "aud": format!("{}#atproto_pds", authority.did),
        "iat": now() + 2,
        "exp": now() + 62,
        "jti": unique(),
    });
    sign(key, &header, &claims)
}

#[test]
fn an_app_that_signs_in_without_its_key_is_known_by_the_keys_it_publishes() {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let usual = app(&world, "usual.example.com", 1, |_| ());
    let public = app(&world, "public.example.com", 2, |document| {
        document["token_endpoint_auth_method"] = json!("none");
        let document = document.as_object_mut().unwrap();
        document.remove("token_endpoint_auth_signing_alg");
        assert!(document.contains_key("jwks"));
    });
    let mut policy = by_members(true, false);
    policy["allowedApps"] = json!([usual.id, public.id]);
    let space = ann.space("listed");
    home.keep_space(&ann, &space, &policy, &[]);
    let ask = |app: &Client| {
        let word = json!({"clientAttestation": attested(app, &ann)});
        Syncer::new(7).authorize(&home, &space, word)
    };
    let first = ask(&usual);
    assert_eq!(first.status, 200, "{}", first.text());
    let reply = ask(&public);
    assert_eq!(
        reply.status,
        200,
        "the policy names the app, and its document has the key: {}",
        reply.text()
    );
}
