//! Who is given a credential, asked over real connections: by each policy
//! and by each kind of asker, with everything that can be wrong with what they
//! show, and with an app or an address of theirs that answers wrongly, slowly
//! or not at all, or while something else happens to the space. And who is
//! told of what: a stranger learns nothing.

use super::super::caller::tests::{Here, start};
use super::*;
use crate::oauth::Told;
use crate::oauth_support::{Client, Reply, claims, now, sign, unique};
use crate::space_support::syncer::Syncer;
use crate::space_support::{Asked, How, Ill, Person, World, alg, by_members, put_over, until};
use serde_json::{Value as Json, json};
use solarpds_space::MAX_TOKEN_LEN;
use solarpds_store::PowerState;
use solarpds_syntax::RecordKey;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// The method all of this is about.
const AUTHORIZE: &str = "com.atproto.space.authorizeSpaceSync";
/// The app that manages a space, as a policy names it.
const MANAGER: &str = "did:web:manager.test#access";
/// Where it is asked.
const CHECK: &str = "https://manager.test/xrpc/com.atproto.managedspace.checkAccess";
/// Where a reader wants to be told.
const READER: &str = "https://reader.test";
/// Where that is asked whether it does.
const CONFIRM_AT: &str = "https://reader.test/xrpc/com.atproto.space.confirmRegistration";

/// Those there are in every test: Ann, who keeps a space, on a server of her
/// own; Ben, who is a member, and Cat, who is a stranger, on another.
struct Cast {
    /// The internet.
    world: Arc<World>,
    /// Ann's server.
    home: Here,
    /// Who keeps the spaces.
    ann: Person,
    /// Who may read and may not write.
    ben: Person,
    /// Who may write and may not read.
    bea: Person,
    /// Who is nobody to Ann.
    cat: Person,
}

/// Starts it all. Nobody but Ann has an account on her server.
fn cast() -> Cast {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let away = |name: &str| {
        let person = Person::new(name, "away.test");
        person.publish(&world);
        person
    };
    let (ben, bea, cat) = (away("ben"), away("bea"), away("cat"));
    Cast {
        world,
        home,
        ann,
        ben,
        bea,
        cat,
    }
}

impl Cast {
    /// A space of Ann's with this policy, where Ben may read and Bea may
    /// write.
    fn space(&self, skey: &str, policy: &Json) -> String {
        let space = self.ann.space(skey);
        let members: &[_] = match policy["$type"].as_str() {
            Some("com.atproto.memberspace.policy") => {
                &[(&self.ben, true, false), (&self.bea, false, true)]
            }
            _ => &[],
        };
        self.home
            .server
            .keep_space(&self.ann, &space, policy, members);
        space
    }

    /// A space as the store has it.
    fn hosted(&self, space: &str) -> Hosted {
        let space = SpaceRef::new(space).unwrap();
        let store = self.home.server.store();
        store.hosted_space(space).unwrap().unwrap()
    }

    /// Who is told of what happens in a space at this moment.
    fn told(&self, space: &str) -> Vec<(String, String)> {
        let store = self.home.server.store();
        store.space_listeners(space, now() * 1_000_000).unwrap()
    }

    /// Has the reader's address say that it wants to be told of anything.
    fn willing(&self, host: &str) {
        let at = format!("https://{host}/xrpc/{CONFIRM}");
        self.world.does(&at, echo);
    }

    /// Has the managing app say this to everyone.
    fn manager_says(&self, says: impl Fn(&Asked) -> Told + Send + Sync + 'static) {
        manager(&self.world, "manager.test");
        self.world.does(CHECK, says);
    }
}

/// Publishes where an app that manages spaces is.
pub fn manager(world: &World, host: &str) {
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
}

/// What is answered to what was asked.
type Answer = fn(&Asked) -> Told;

/// An answer.
pub fn says(status: u16, body: impl ToString) -> Told {
    Told {
        status,
        retry_after: None,
        body: body.to_string().into_bytes(),
    }
}

/// The answer of an app that manages a space.
fn may(read: bool) -> Told {
    says(200, json!({"read": read, "write": false}))
}

/// What an address says that knows of its registration.
pub fn echo(asked: &Asked) -> Told {
    says(200, json!({"challenge": asked.json["challenge"]}))
}

/// The policy for the authority alone.
fn personal() -> Json {
    json!({"$type": "com.atproto.personalspace.policy"})
}

/// The policy that leaves it to an app.
pub fn managed(app: &str) -> Json {
    json!({"$type": "com.atproto.managedspace.policy", "managingApp": app})
}

/// The same policy, for these apps alone.
fn only(mut policy: Json, apps: &[&Client]) -> Json {
    policy["allowedApps"] = apps.iter().map(|app| app.id.clone()).collect();
    policy
}

/// A delegation token: `from` sends whoever has it to read `space`. `more` is
/// put over the claims it would have. It was made in two seconds' time, since
/// one from the second in which a server started may have been used before.
pub fn sent(from: &Person, space: &str, more: Json) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let mut claims = json!({
        "iss": from.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 62,
        "jti": unique(),
    });
    put_over(&mut claims, more);
    let header = json!({
        "typ": "atproto-space-delegation+jwt",
        "alg": alg(&from.key),
        "kid": "#atproto",
    });
    sign(&from.key, &header, &claims)
}

/// An app's word for who it is, to the authority of `space`.
pub fn attested(app: &Client, space: &str, more: Json) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let (kid, key) = app.signs.as_ref().unwrap();
    let mut claims = json!({
        "iss": app.id,
        "sub": app.id,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 62,
        "jti": unique(),
    });
    put_over(&mut claims, more);
    let header = json!({"typ": "atproto-client-attestation+jwt", "alg": "ES256", "kid": kid});
    sign(key, &header, &claims)
}

/// An app that has a key, at this name.
pub fn app(world: &World, host: &str, seed: u8) -> Client {
    let mut app = Client::keyed(seed);
    app.id = format!("https://{host}/client.json");
    app.redirect_uri = format!("https://{host}/callback");
    app.publish_for_spaces(world, "atproto");
    app
}

/// The key every credential here is for.
fn key() -> String {
    Syncer::new(7).credential_key()
}

/// How many have asked so far, each from a network of its own: how often one
/// may have this server ask others is not what is held here.
static NETWORKS: AtomicUsize = AtomicUsize::new(0);

/// Asks for a credential, with this besides the space and the key.
fn authorize(here: &Here, space: &str, more: Json) -> Reply {
    let network = NETWORKS.fetch_add(1, Ordering::SeqCst);
    authorize_from(here, 1000 + network, space, more)
}

/// The same from one network.
pub fn authorize_from(here: &Here, network: usize, space: &str, more: Json) -> Reply {
    let mut input = json!({"space": space, "credentialKey": key()});
    put_over(&mut input, more);
    ask(here, network, &input)
}

/// Sends a request as it is.
fn ask(here: &Here, network: usize, input: &Json) -> Reply {
    let headers = format!(
        "Content-Type: application/json\r\nX-Forwarded-For: 20.{}.{}.1\r\n",
        network / 256,
        network % 256
    );
    here.server
        .ask("POST", AUTHORIZE, &headers, &input.to_string())
}

/// What goes with a request to be told of changes with this secret.
fn notify(token: &str) -> Json {
    json!({"endpoint": READER, "token": token})
}

/// Holds an answer to be a credential.
fn given(reply: &Reply) -> String {
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()["credential"].as_str().unwrap().to_owned()
}

/// Holds an answer to be a refusal of this name, which gives nothing away.
#[track_caller]
fn refused(reply: &Reply, status: u16, error: &str) {
    assert_eq!(reply.error(), (status, error.into()), "{}", reply.text());
    assert_eq!(reply.json()["credential"], Json::Null);
}

#[test]
fn each_policy_lets_in_whom_it_names_and_the_apps_it_names() {
    let cast = cast();
    let listed = app(&cast.world, "listed.example.com", 1);
    let other = app(&cast.world, "other.example.com", 2);
    // It lets Ben read through any app, and the one app for anyone.
    let (ben, client) = (in_query(&cast.ben.did), in_query(&listed.id));
    cast.manager_says(move |asked| {
        let says = |name: &str, value: &str| asked.at.contains(&format!("&{name}={value}"));
        may(says("repo", &ben) || says("clientId", &client))
    });
    let open = by_members(true, false);
    let closed = by_members(false, false);
    // For Ann, Ben, Bea, Cat and nobody, each through no app, the one that is
    // listed and another: let in, refused as if there were no space, or
    // refused for the app.
    let policies = [
        ("personal", personal(), ["yyy", "nnn", "nnn", "nnn", "nnn"]),
        (
            "members",
            closed.clone(),
            ["yyy", "yyy", "nnn", "nnn", "nnn"],
        ),
        ("public", open.clone(), ["yyy", "yyy", "yyy", "yyy", "yyy"]),
        (
            "listed",
            only(closed.clone(), &[&listed]),
            ["aya", "aya", "nnn", "nnn", "nnn"],
        ),
        (
            "none",
            only(closed, &[]),
            ["aaa", "aaa", "nnn", "nnn", "nnn"],
        ),
        (
            "public-listed",
            only(open, &[&listed]),
            ["aya", "aya", "aya", "aya", "aya"],
        ),
        (
            "managed",
            managed(MANAGER),
            ["yyy", "yyy", "nyn", "nyn", "nyn"],
        ),
    ];
    let askers = [
        Some(&cast.ann),
        Some(&cast.ben),
        Some(&cast.bea),
        Some(&cast.cat),
        None,
    ];
    for (name, policy, expected) in policies {
        let space = cast.space(name, &policy);
        for (asker, expected) in askers.iter().zip(expected) {
            for (app, expected) in [None, Some(&listed), Some(&other)]
                .iter()
                .zip(expected.chars())
            {
                let mut more = json!({});
                if let Some(asker) = asker {
                    more["delegationToken"] = sent(asker, &space, json!({})).into();
                }
                if let Some(app) = app {
                    more["clientAttestation"] = attested(app, &space, json!({})).into();
                }
                let reply = authorize(&cast.home, &space, more);
                let got = match reply.error() {
                    (200, _) => 'y',
                    (400, error) if error == "SpaceNotFound" => 'n',
                    (400, error) if error == "AppNotAuthorized" => 'a',
                    _ => '?',
                };
                let who = asker.map(|asker| &asker.handle);
                let app = app.map(|app| &app.id);
                let text = reply.text();
                assert_eq!(got, expected, "{name}, {who:?} through {app:?}: {text}");
            }
        }
    }
}

/// Text as it stands in what follows a `?`.
fn in_query(text: &str) -> String {
    text.replace(':', "%3A").replace('/', "%2F")
}

#[test]
fn a_stranger_cannot_tell_a_space_they_may_not_read_from_one_that_is_not_there() {
    let cast = cast();
    let gone = cast.space("gone", &personal());
    let store = cast.home.server.store();
    store
        .space_delete(&cast.hosted(&gone), now() * 1_000_000)
        .unwrap();
    let app = app(&cast.world, "app.example.com", 1);
    let spaces = [
        cast.ann.space("never"),
        cast.space("personal", &personal()),
        cast.space("members", &by_members(false, true)),
        // Which apps it is for is said only to those who may read it.
        cast.space("listed", &only(by_members(false, false), &[])),
        gone,
    ];
    cast.willing("reader.test");
    // What is answered, and whom that had this server ask. Each is another
    // stranger, whom it has never heard of.
    let seen = |space: &str, name: String, attests: bool| {
        let stranger = Person::new(&name, "away.test");
        stranger.publish(&cast.world);
        cast.world.asked();
        let mut more = json!({
            "delegationToken": sent(&stranger, space, json!({})),
            "notify": notify("secret"),
        });
        if attests {
            more["clientAttestation"] = attested(&app, space, json!({})).into();
        }
        let named = authorize(&cast.home, space, more);
        let asked = cast.world.asked().len();
        let nobody = authorize(&cast.home, space, json!({"notify": notify("secret")}));
        assert_eq!(named.text(), nobody.text());
        assert_eq!(cast.world.asked().len(), 0);
        refused(&named, 400, "SpaceNotFound");
        let heads: Vec<_> = named
            .headers
            .iter()
            .filter(|(name, _)| name != "date")
            .cloned()
            .collect();
        (named.status, named.text(), heads, asked)
    };
    for attests in [true, false] {
        // The app is known after this, and then asked for nowhere.
        let first = seen(&spaces[0], format!("first-{attests}"), attests);
        assert_eq!(first.3, if attests { 2 } else { 1 });
        for (at, space) in spaces.iter().enumerate() {
            let mut same = seen(space, format!("stranger-{attests}-{at}"), attests);
            assert_eq!(same.3, 1, "{space}");
            same.3 = first.3;
            assert_eq!(same, first, "{space}");
        }
    }
}

#[test]
fn a_token_that_is_not_all_it_has_to_be_lets_nobody_in_anywhere() {
    let cast = cast();
    // Not even where none is needed: whoever sends one means something by it.
    let space = cast.space("public", &by_members(true, true));
    let other = cast.space("other", &by_members(true, true));
    let nobody = Person::new("nobody", "away.test");
    let old = now() - 100;
    let forged = |more: Json| {
        // Signed by another, and old enough that nobody's document is read
        // again for it.
        let mut claims = json!({"iss": cast.ben.did, "iat": now() - 30});
        put_over(&mut claims, more);
        sent(&cast.cat, &space, claims)
    };
    let header = |header: Json| {
        let claims = claims(&sent(&cast.ben, &space, json!({})));
        let mut all = json!({
            "typ": "atproto-space-delegation+jwt", "alg": "ES256K", "kid": "#atproto",
        });
        put_over(&mut all, header);
        sign(&cast.ben.key, &all, &claims)
    };
    let ben = |more| sent(&cast.ben, &space, more);
    let whole = ben(json!({}));
    let tokens = [
        ("not one", "nonsense".into()),
        ("nothing", String::new()),
        ("of three parts", "a.b.c".into()),
        ("signed by another", forged(json!({}))),
        // By one letter: by more, what is left can still be read as a
        // signature, and one that is wrong could be by a key that is new.
        ("cut short", whole[..whole.len() - 1].into()),
        ("for another space", sent(&cast.ben, &other, json!({}))),
        (
            "for another server",
            ben(json!({"aud": format!("{}#atproto_pds", cast.cat.did)})),
        ),
        ("for no service", ben(json!({"aud": cast.ann.did}))),
        ("over", ben(json!({"iat": old, "exp": old + 60}))),
        (
            "of the future",
            ben(json!({"iat": now() + 60, "exp": now() + 120})),
        ),
        ("for a year", ben(json!({"exp": now() + 365 * 86_400}))),
        ("with no name", ben(json!({"jti": null}))),
        ("too long", ben(json!({"jti": "x".repeat(MAX_TOKEN_LEN)}))),
        ("with no end", ben(json!({"exp": null}))),
        ("from before the start", ben(json!({"iat": now() - 30}))),
        ("from who knows when", ben(json!({"iat": null}))),
        (
            "of another kind",
            header(json!({"typ": "atproto-space-credential+jwt"})),
        ),
        ("of no kind", header(json!({"typ": null}))),
        ("by another key", header(json!({"kid": "#atproto_kem"}))),
        ("with something to heed", header(json!({"crit": ["b64"]}))),
    ];
    for (what, token) in tokens {
        let reply = authorize(&cast.home, &space, json!({"delegationToken": token}));
        assert_eq!(
            reply.error(),
            (400, "InvalidDelegationToken".into()),
            "{what}: {}",
            reply.text()
        );
    }
    // Whether there is anyone of that name cannot be found out just now, and
    // that is not a no.
    let by_nobody = sent(&nobody, &space, json!({}));
    let reply = authorize(&cast.home, &space, json!({"delegationToken": by_nobody}));
    refused(&reply, 503, "ServiceUnavailable");
    assert!(reply.header("retry-after").is_some());
    // And with nothing wrong it is good, as it was all the time.
    given(&authorize(
        &cast.home,
        &space,
        json!({"delegationToken": whole}),
    ));
}

#[test]
fn a_token_is_only_good_if_whom_it_is_from_made_it() {
    let cast = cast();
    // Nothing is from before the server started any more, which would be
    // reason enough to refuse it.
    cast.home.memory.skip_ms(700_000);
    let space = cast.space("members", &by_members(false, false));
    let with = |by: &Person| {
        let claims = json!({"iss": cast.ben.did, "iat": now() - 30, "jti": "the same"});
        let token = sent(by, &space, claims);
        authorize(&cast.home, &space, json!({"delegationToken": token}))
    };
    refused(&with(&cast.cat), 400, "InvalidDelegationToken");
    refused(&with(&cast.ann), 400, "InvalidDelegationToken");
    given(&with(&cast.ben));
}

#[test]
fn an_attestation_that_is_not_all_it_has_to_be_is_refused_even_where_none_is_asked_for() {
    let cast = cast();
    let space = cast.space("public", &by_members(true, true));
    let good = app(&cast.world, "app.example.com", 1);
    let mut thief = app(&cast.world, "thief.example.com", 2);
    let own = attested(&thief, &space, json!({}));
    thief.id = good.id.clone();
    let mut keyless = Client::public(3);
    keyless.id = "https://keyless.example.com/client.json".into();
    keyless.redirect_uri = "https://keyless.example.com/callback".into();
    keyless.publish_for_spaces(&cast.world, "atproto");
    keyless.signs = Client::keyed(3).signs;
    let mut missing = Client::keyed(4);
    missing.id = "https://missing.example.com/client.json".into();
    let by = |app: &Client, more| attested(app, &space, more);
    let session = good.assertion(json!({"aud": format!("{}#atproto_pds", cast.ann.did)}));
    let old = now() - 100;
    let tokens = [
        ("not one", "nonsense".into()),
        ("nothing", String::new()),
        ("an app's word to sign in with", session),
        ("signed by another app", by(&thief, json!({}))),
        ("by an app that has no key", by(&keyless, json!({}))),
        ("by an app that is not there", by(&missing, json!({}))),
        (
            "for the space's DID alone",
            by(&good, json!({"aud": cast.ann.did})),
        ),
        (
            "about another",
            by(&good, json!({"sub": thief.redirect_uri})),
        ),
        ("over", by(&good, json!({"iat": old, "exp": old + 60}))),
        ("of the future", by(&good, json!({"iat": now() + 60}))),
        ("for a day", by(&good, json!({"exp": now() + 86_400}))),
        ("with no name", by(&good, json!({"jti": null}))),
        (
            "too long",
            by(&good, json!({"jti": "x".repeat(MAX_TOKEN_LEN)})),
        ),
        (
            "from before the start",
            by(&good, json!({"iat": now() - 30})),
        ),
    ];
    for (what, token) in tokens {
        let reply = authorize(&cast.home, &space, json!({"clientAttestation": token}));
        assert_eq!(
            reply.error(),
            (400, "InvalidClientAttestation".into()),
            "{what}: {}",
            reply.text()
        );
    }
    given(&authorize(
        &cast.home,
        &space,
        json!({"clientAttestation": own}),
    ));
    // One that is out of its time, or for someone else, has nobody asked for
    // the keys it would be checked with.
    let far = app(&cast.world, "far.example.com", 5);
    cast.world.asked();
    for wrong in [json!({"aud": "did:web:else.test"}), json!({"exp": old})] {
        let token = by(&far, wrong);
        let reply = authorize(&cast.home, &space, json!({"clientAttestation": token}));
        refused(&reply, 400, "InvalidClientAttestation");
    }
    assert_eq!(cast.world.asked().len(), 0);
}

/// An app that signs in without a key is known by one that its document lists
/// all the same, and by no other. Where the document lists none it can only
/// be told so: an address for them is not asked.
#[test]
fn an_app_that_signs_in_without_a_key_is_known_by_the_one_it_lists() {
    let cast = cast();
    let space = cast.space("public", &by_members(true, true));
    let show = |host: &str, change: &dyn Fn(&mut Json)| {
        let mut app = Client::keyed(1);
        app.id = format!("https://{host}/client.json");
        let mut document = app.document("atproto");
        document["token_endpoint_auth_method"] = json!("none");
        let fields = document.as_object_mut().unwrap();
        fields.remove("token_endpoint_auth_signing_alg");
        change(&mut document);
        cast.world.put(&app.id, document.to_string());
        cast.world.asked();
        let ask = |app: &Client| {
            let token = attested(app, &space, json!({}));
            authorize(&cast.home, &space, json!({"clientAttestation": token}))
        };
        let own = ask(&app);
        let asked = cast.world.asked();
        let asked: Vec<&str> = asked.iter().map(|asked| &*asked.at).collect();
        assert_eq!(asked, [&*app.id]);
        app.signs = Client::keyed(2).signs;
        (own, ask(&app))
    };
    let (own, others) = show("has.example.com", &|_| ());
    given(&own);
    refused(&others, 400, "InvalidClientAttestation");
    let says = |reply: &Reply| reply.json()["message"].as_str().unwrap().to_owned();
    assert!(says(&others).contains("not signed with a key of the app"));
    let elsewhere = json!("https://keys.example.org/jwks.json");
    for (host, name, value) in [
        ("none.example.com", "jwks", json!({"keys": []})),
        ("broken.example.com", "jwks", json!("nonsense")),
        ("elsewhere.example.com", "jwks_uri", elsewhere),
    ] {
        let (own, _) = show(host, &|document| {
            document.as_object_mut().unwrap().remove("jwks");
            document[name] = value.clone();
        });
        refused(&own, 400, "InvalidClientAttestation");
        assert!(says(&own).contains("lists no key"), "{}", own.text());
    }
}

#[test]
fn an_app_that_changed_its_key_is_known_by_the_new_one() {
    let cast = cast();
    let mut app = app(&cast.world, "app.example.com", 1);
    let space = cast.space("listed", &only(by_members(true, true), &[&app]));
    let with = |app: &Client| {
        let token = attested(app, &space, json!({}));
        authorize(&cast.home, &space, json!({"clientAttestation": token}))
    };
    given(&with(&app));
    app.signs = Client::keyed(9).signs;
    app.publish_for_spaces(&cast.world, "atproto");
    // Its document was read a moment ago, and is not read at every word that
    // is no good.
    cast.world.asked();
    refused(&with(&app), 400, "InvalidClientAttestation");
    assert_eq!(cast.world.count_asked(&app.id), 0);
    cast.home.memory.skip_ms(2 * SURE_MS);
    given(&with(&app));
    assert_eq!(cast.world.count_asked(&app.id), 1);
}

#[test]
fn a_token_is_good_once() {
    let cast = cast();
    let app = app(&cast.world, "app.example.com", 1);
    let space = cast.space("members", &by_members(false, false));
    let token = sent(&cast.ben, &space, json!({}));
    let word = attested(&app, &space, json!({}));
    let with = |token: &str, word: Option<&str>| {
        let more = json!({"delegationToken": token, "clientAttestation": word});
        authorize(&cast.home, &space, more)
    };
    // A fault in the one does not use up the other, and nobody can use up
    // what is another's.
    let named = claims(&token);
    let theirs = json!({"iss": cast.ben.did, "jti": named["jti"], "iat": now() - 30});
    let stolen = sent(&cast.cat, &space, theirs);
    cast.home.memory.skip_ms(700_000);
    refused(&with(&stolen, None), 400, "InvalidDelegationToken");
    refused(&with(&token, Some("x")), 400, "InvalidClientAttestation");
    refused(&with(&stolen, Some(&word)), 400, "InvalidDelegationToken");
    given(&with(&token, Some(&word)));
    refused(&with(&token, None), 400, "InvalidDelegationToken");
    let another = sent(&cast.ben, &space, json!({}));
    refused(
        &with(&another, Some(&word)),
        400,
        "InvalidClientAttestation",
    );
    // The same words with the other signature there is are no new token.
    let other = crate::space_support::with_other_signature(cast.ben.key.curve(), &token);
    assert_ne!(with(&other, None).status, 200);
}

#[test]
fn of_many_who_show_one_token_at_the_same_moment_one_is_let_in() {
    let cast = cast();
    let space = cast.space("members", &by_members(false, false));
    let token = sent(&cast.ben, &space, json!({}));
    let ready = std::sync::Barrier::new(8);
    let statuses: Vec<u16> = std::thread::scope(|scope| {
        let one = || {
            ready.wait();
            authorize(&cast.home, &space, json!({"delegationToken": token})).status
        };
        let all: Vec<_> = (0..8).map(|_| scope.spawn(one)).collect();
        all.into_iter().map(|one| one.join().unwrap()).collect()
    });
    let good = statuses.iter().filter(|status| **status == 200).count();
    assert_eq!(good, 1, "{statuses:?}");
}

#[test]
fn a_credential_says_whose_it_is_and_every_server_with_a_repo_there_takes_it_for_its_time() {
    let cast = cast();
    let away = start(&cast.world, "away.test", &[&cast.ben]);
    let space = cast.space("members", &by_members(false, true));
    let note = json!({"$type": "com.example.note", "text": "hello"});
    cast.home
        .server
        .write(&cast.ann, &space, "com.example.note/one", &note);
    away.server
        .write(&cast.ben, &space, "com.example.note/one", &note);

    let mut syncer = Syncer::new(7);
    let more = || json!({"delegationToken": sent(&cast.ben, &space, json!({}))});
    let before = now();
    let reply = syncer.authorize(&cast.home.server, &space, more());
    let credential = given(&reply);
    let said = claims(&credential);
    assert_eq!(said["iss"], json!(cast.ann.did));
    assert_eq!(said["sub"], json!(space));
    assert_eq!(said["cnf"], json!({"kid": syncer.credential_key()}));
    let made = said["iat"].as_u64().unwrap();
    assert!((before..=now()).contains(&made));
    assert_eq!(said["exp"], json!(made + 600));
    let read = Token::read(Kind::Credential, &credential).unwrap();
    read.signed_by(&cast.ann.key.public()).unwrap();
    // The next is another, though all that was asked is the same.
    let next = given(&syncer.authorize(&cast.home.server, &space, more()));
    assert_ne!(claims(&next)["jti"], said["jti"]);

    let reads = || {
        let target = format!("com.atproto.space.listWriters?space={space}");
        [
            cast.home.show(&syncer, &space, &cast.ann),
            away.show(&syncer, &space, &cast.ben),
            syncer.read_host(&cast.home.server, &cast.ann, &target),
        ]
    };
    for reply in reads() {
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    for here in [&cast.home, &away] {
        here.set_clock(made + 610);
    }
    for reply in reads() {
        assert_eq!(reply.error(), (401, "JwtExpired".into()));
    }
}

#[test]
fn what_is_not_written_as_it_has_to_be_is_refused_before_anything_is_looked_at() {
    let cast = cast();
    let space = cast.space("public", &by_members(true, true));
    let wrong = [
        json!({"space": null}),
        json!({"space": 1}),
        json!({"space": "nonsense"}),
        json!({"space": format!("at://{}/com.example.room/public", cast.ann.did)}),
        json!({"credentialKey": null}),
        json!({"credentialKey": "nonsense"}),
        // It has to be one that a browser can have, which has the other curve
        // alone.
        json!({"credentialKey": cast.ann.key.public().to_did_key()}),
        json!({"delegationToken": 1}),
        json!({"clientAttestation": ["x"]}),
        json!({"notify": READER}),
        json!({"notify": {"endpoint": READER}}),
        json!({"notify": {"token": "secret"}}),
        json!({"notify": {"endpoint": "nonsense", "token": "secret"}}),
        json!({"notify": {"endpoint": READER, "token": "x".repeat(513)}}),
    ];
    cast.world.asked();
    for more in wrong {
        let reply = authorize(&cast.home, &space, more.clone());
        assert_eq!(reply.error(), (400, "InvalidRequest".into()), "{more}");
    }
    assert_eq!(cast.world.asked().len(), 0);
    let whole = json!({"notify": {"endpoint": READER, "token": "x".repeat(512)}});
    cast.willing("reader.test");
    given(&authorize(&cast.home, &space, whole));
}

#[test]
fn an_authority_that_is_not_here_or_not_active_keeps_no_space_here() {
    let cast = cast();
    let space = cast.space("public", &by_members(true, true));
    let elsewhere = cast.cat.space("public");
    // Whatever is brought is not looked at.
    for more in [json!({}), json!({"delegationToken": "nonsense"})] {
        let reply = authorize(&cast.home, &elsewhere, more);
        refused(&reply, 400, "SpaceNotFound");
    }
    // It may be deactivated while someone else is asked.
    cast.willing("reader.test");
    let (kept, ann) = (cast.home.server.store(), cast.ann.did.clone());
    let kept = std::sync::Mutex::new(kept);
    cast.world.does(CONFIRM_AT, move |asked| {
        hold(&kept).deactivate(&ann, now() * 1_000_000).unwrap();
        echo(asked)
    });
    let reply = authorize(&cast.home, &space, json!({"notify": notify("secret")}));
    refused(&reply, 400, "RepoDeactivated");
    for more in [json!({}), json!({"delegationToken": "nonsense"})] {
        let reply = authorize(&cast.home, &space, more);
        refused(&reply, 400, "RepoDeactivated");
    }
}

#[test]
fn who_kept_a_copy_is_told_that_the_space_is_deleted_and_after_a_month_that_there_is_none() {
    let cast = cast();
    let open = cast.space("open", &by_members(true, true));
    let closed = cast.space("closed", &by_members(false, false));
    let own = cast.space("own", &personal());
    let store = cast.home.server.store();
    for space in [&open, &closed, &own] {
        store
            .space_delete(&cast.hosted(space), now() * 1_000_000)
            .unwrap();
    }
    // Whoever asks, and whatever they bring: nobody may be left who would
    // speak for them.
    for space in [&open, &closed] {
        for more in [
            json!({}),
            json!({"delegationToken": "nonsense"}),
            json!({"delegationToken": sent(&cast.cat, space, json!({}))}),
        ] {
            refused(&authorize(&cast.home, space, more), 400, "SpaceDeleted");
        }
    }
    // That there was one for Ann alone is for Ann alone to know.
    let by = |person: &Person| {
        let token = sent(person, &own, json!({}));
        authorize(&cast.home, &own, json!({"delegationToken": token}))
    };
    refused(&by(&cast.ann), 400, "SpaceDeleted");
    refused(&by(&cast.cat), 400, "SpaceNotFound");
    refused(
        &authorize(&cast.home, &own, json!({})),
        400,
        "SpaceNotFound",
    );
    let reply = authorize(&cast.home, &own, json!({"delegationToken": "nonsense"}));
    refused(&reply, 400, "InvalidDelegationToken");

    cast.home.set_clock(now() + 31 * 86_400);
    for space in [&open, &closed, &own] {
        refused(
            &authorize(&cast.home, space, json!({})),
            400,
            "SpaceNotFound",
        );
    }
}

#[test]
fn a_space_nobody_but_its_authority_reads_needs_its_spaces_on_for_a_credential() {
    let cast = cast();
    let space = cast.space("own", &personal());
    let mut document = cast.ann.document();
    document["verificationMethod"]
        .as_array_mut()
        .unwrap()
        .retain(|method| !method["id"].as_str().unwrap().ends_with("_kem"));
    let store = cast.home.server.store();
    let mut bytes = Vec::new();
    let document = solarpds_drisl::from_json(document.to_string().as_bytes()).unwrap();
    assert!(document.encode(&mut bytes));
    store
        .set_identity(
            &cast.ann.did,
            Some(&cast.ann.handle),
            &bytes,
            now() * 1_000_000,
        )
        .unwrap();
    let token = sent(&cast.ann, &space, json!({}));
    let reply = authorize(&cast.home, &space, json!({"delegationToken": token}));
    refused(&reply, 400, "InvalidRequest");
    let said = reply.json()["message"].as_str().unwrap().to_owned();
    assert!(said.contains("`solarpds spaces on`"), "{said}");
    // Nobody else is told so much as that it is there.
    let token = sent(&cast.cat, &space, json!({}));
    let reply = authorize(&cast.home, &space, json!({"delegationToken": token}));
    refused(&reply, 400, "SpaceNotFound");
}

#[test]
fn the_app_that_manages_a_space_is_asked_who_may_read_each_time_and_told_no_more() {
    let cast = cast();
    let app = app(&cast.world, "app.example.com", 1);
    let space = cast.space("managed", &managed(MANAGER));
    cast.manager_says(|_| may(true));
    cast.world.asked();
    let token = sent(&cast.ben, &space, json!({}));
    let word = attested(&app, &space, json!({}));
    let both = json!({"delegationToken": token, "clientAttestation": word});
    for (more, rest) in [
        (
            both,
            format!(
                "&repo={}&clientId={}",
                in_query(&cast.ben.did),
                in_query(&app.id)
            ),
        ),
        (json!({}), String::new()),
        (json!({}), String::new()),
    ] {
        given(&authorize(&cast.home, &space, more));
        let asked = cast.world.first_asked(CHECK);
        assert_eq!(
            asked.at,
            format!("{CHECK}?space={}{rest}", in_query(&space))
        );
        assert_eq!((asked.method, asked.json), ("GET", Json::Null));
        let authorization = asked.authorization.unwrap();
        let token = authorization.strip_prefix("Bearer ").unwrap();
        let said = claims(token);
        assert_eq!(said["iss"], json!(cast.ann.did));
        assert_eq!(said["aud"], json!(MANAGER));
        assert_eq!(said["lxm"], json!("com.atproto.managedspace.checkAccess"));
        let lasts = said["exp"].as_u64().unwrap() - now();
        assert!(lasts <= 60, "{lasts}");
        solarpds_repo::token::verify_service_either(token, &cast.ann.key.public()).unwrap();
    }
    // The authority has no need to ask.
    let token = sent(&cast.ann, &space, json!({}));
    given(&authorize(
        &cast.home,
        &space,
        json!({"delegationToken": token}),
    ));
    assert_eq!(cast.world.count_asked(CHECK), 0);
}

#[test]
fn an_app_that_gives_no_answer_has_neither_let_anyone_in_nor_put_them_out() {
    let cast = cast();
    let space = cast.space("managed", &managed(MANAGER));
    cast.willing("reader.test");
    cast.manager_says(|_| may(true));
    let ask = || authorize(&cast.home, &space, json!({"notify": notify("secret")}));
    given(&ask());
    assert_eq!(cast.told(&space).len(), 1);
    let no_answers: [(&str, Answer); 12] = [
        ("nothing", |_| says(200, "")),
        ("a page", |_| says(200, "<p>welcome</p>")),
        ("an empty one", |_| says(200, "{}")),
        ("half of it", |_| says(200, r#"{"read": true}"#)),
        ("the other half", |_| says(200, r#"{"write": true}"#)),
        ("a word", |_| {
            says(200, r#"{"read": "true", "write": true}"#)
        }),
        ("a number", |_| says(200, r#"{"read": 1, "write": 1}"#)),
        ("another status", |_| {
            says(204, r#"{"read": true, "write": true}"#)
        }),
        ("a way on", |_| {
            says(302, r#"{"read": true, "write": true}"#)
        }),
        ("a refusal", |_| says(403, r#"{"error": "Forbidden"}"#)),
        ("no method", |_| {
            says(501, r#"{"error": "MethodNotImplemented"}"#)
        }),
        ("a failure", |_| says(503, "")),
    ];
    for (what, no_answer) in no_answers {
        cast.world.does(CHECK, no_answer);
        let reply = ask();
        assert_eq!(reply.error(), (502, "UpstreamFailure".into()), "{what}");
        assert_eq!(cast.told(&space).len(), 1, "{what}");
    }
    cast.world.make("manager.test", Ill::Down);
    refused(&ask(), 502, "UpstreamFailure");
    cast.world.heal("manager.test");
    // An app whose name nobody knows, and one that does not say where it is.
    for app in ["did:web:nowhere.test#access", "did:web:manager.test#other"] {
        let space = cast.space("lost", &managed(app));
        refused(
            &authorize(&cast.home, &space, json!({})),
            502,
            "UpstreamFailure",
        );
    }
    assert_eq!(cast.told(&space).len(), 1);
    // A no is one, and whoever is put out is told nothing more.
    cast.world.does(CHECK, |_| may(false));
    refused(&ask(), 400, "SpaceNotFound");
    assert_eq!(cast.told(&space), []);
}

#[test]
fn where_there_is_no_turn_to_ask_anyone_that_is_said_and_is_nobody_elses_doing() {
    let cast = cast();
    let space = cast.space("managed", &managed(MANAGER));
    cast.manager_says(|_| may(true));
    // The strangers of one network may have apps asked so many times and no
    // more.
    let mut turns = 0;
    let reply = loop {
        let reply = authorize_from(&cast.home, 1, &space, json!({}));
        if reply.status != 200 {
            break reply;
        }
        turns += 1;
        assert!(turns <= 300);
    };
    assert_eq!(turns, 300);
    refused(&reply, 429, "RateLimitExceeded");
    assert!(reply.header("retry-after").is_some());
    given(&authorize_from(&cast.home, 2, &space, json!({})));
    // Nor can it be found out then where an app is that nobody knows of yet.
    let lost = cast.space("lost", &managed("did:web:nowhere.test#access"));
    let reply = authorize_from(&cast.home, 1, &lost, json!({}));
    refused(&reply, 429, "RateLimitExceeded");
    let reply = authorize_from(&cast.home, 2, &lost, json!({}));
    refused(&reply, 502, "UpstreamFailure");
    // The reader's own address is asked by another count, which is less.
    let open = cast.space("open", &by_members(true, true));
    cast.willing("reader.test");
    let more = |n: usize| json!({"notify": notify(&format!("secret {n}"))});
    let mut turns = 0;
    let reply = loop {
        let reply = authorize_from(&cast.home, 1, &open, more(turns));
        if reply.status == 429 {
            break reply;
        }
        turns += 1;
        assert!(turns <= 30);
    };
    assert_eq!(turns, 30);
    refused(&reply, 429, "RateLimitExceeded");
    given(&authorize_from(&cast.home, 2, &open, more(99)));
}

#[test]
fn an_app_that_says_only_now_where_it_is_is_asked_there() {
    let cast = cast();
    let space = cast.space("managed", &managed(MANAGER));
    let bare = json!({"id": "did:web:manager.test", "service": []});
    cast.world.put(
        "https://manager.test/.well-known/did.json",
        bare.to_string(),
    );
    let ask = || authorize(&cast.home, &space, json!({}));
    refused(&ask(), 502, "UpstreamFailure");
    cast.manager_says(|_| may(true));
    // What was read of it is read again once a minute at most.
    cast.home.memory.skip_ms(61_000);
    given(&ask());
}

#[test]
fn what_takes_too_long_to_answer_is_not_waited_for() {
    let cast = cast();
    let manages = cast.space("managed", &managed(MANAGER));
    let open = cast.space("open", &by_members(true, true));
    cast.manager_says(|_| may(true));
    cast.willing("reader.test");
    // Where the app is asked is known after this.
    given(&authorize(&cast.home, &manages, json!({})));
    cast.world.asked();
    for host in ["manager.test", "reader.test"] {
        // What is there is right, and comes too late.
        cast.world.make(host, Ill::Slow(Duration::from_secs(12)));
    }
    std::thread::scope(|scope| {
        let began = Instant::now();
        let app = scope.spawn(|| authorize(&cast.home, &manages, json!({})));
        let own = scope.spawn(|| authorize(&cast.home, &open, json!({"notify": notify("x")})));
        // Nobody else waits for them: the store is free.
        until("neither is asked", || {
            cast.world.count_asked(CHECK) + cast.world.count_asked(CONFIRM_AT) == 2
        });
        given(&authorize(&cast.home, &open, json!({})));
        assert!(began.elapsed() < Duration::from_secs(8));
        refused(&app.join().unwrap(), 502, "UpstreamFailure");
        refused(&own.join().unwrap(), 400, "RegistrationNotConfirmed");
        assert!(began.elapsed() < Duration::from_secs(12));
    });
    assert_eq!(cast.told(&open), []);
}

#[test]
fn a_credential_goes_by_the_policy_there_is_once_an_app_has_answered() {
    let cast = cast();
    let space = cast.space("managed", &managed(MANAGER));
    let change = |policy: Json| {
        let store = cast.home.server.store();
        let hosted = cast.hosted(&space);
        move || {
            let policy = policy.to_string();
            let policy = Policy::read(&from_json(policy.as_bytes()).unwrap()).unwrap();
            store
                .space_update(&hosted, &policy, now() * 1_000_000)
                .unwrap();
        }
    };
    let by_ben = || {
        let token = sent(&cast.ben, &space, json!({}));
        authorize(&cast.home, &space, json!({"delegationToken": token}))
    };
    let changing = |policy: Json| {
        let change = std::sync::Mutex::new(change(policy));
        cast.manager_says(move |_| {
            (hold(&change))();
            may(true)
        });
    };
    // The yes was the app's to say, and is no longer.
    changing(personal());
    refused(&by_ben(), 400, "SpaceNotFound");
    // It is another's to say now, who says no.
    change(managed(MANAGER))();
    manager(&cast.world, "other.test");
    let other = "https://other.test/xrpc/com.atproto.managedspace.checkAccess";
    cast.world.does(other, |_| may(false));
    changing(managed("did:web:other.test#access"));
    refused(&by_ben(), 400, "SpaceNotFound");
    assert_eq!(cast.world.count_asked(other), 1);
    // And where everyone may read, a no is worth as little as a yes.
    change(managed(MANAGER))();
    let open = std::sync::Mutex::new(change(by_members(true, true)));
    cast.manager_says(move |_| {
        (hold(&open))();
        may(false)
    });
    given(&by_ben());

    // One that is changed at every question is not asked about for ever.
    change(managed(MANAGER))();
    let (store, hosted) = (
        std::sync::Mutex::new(cast.home.server.store()),
        cast.hosted(&space),
    );
    let turn = AtomicUsize::new(0);
    cast.manager_says(move |_| {
        let policy = Policy::Managed {
            app: MANAGER.into(),
            publish_policy: turn.fetch_add(1, Ordering::SeqCst).is_multiple_of(2),
        };
        hold(&store)
            .space_update(&hosted, &policy, now() * 1_000_000)
            .unwrap();
        may(true)
    });
    cast.world.asked();
    refused(&by_ben(), 503, "ServiceUnavailable");
    assert_eq!(cast.world.count_asked(CHECK), 4);
}

#[test]
fn what_happens_to_a_space_while_a_reader_confirms_counts() {
    let cast = cast();
    let space = cast.space("members", &by_members(false, false));
    let by_ben = || {
        let token = sent(&cast.ben, &space, json!({}));
        let more = json!({"delegationToken": token, "notify": notify("secret")});
        authorize(&cast.home, &space, more)
    };
    let meanwhile = |happens: fn(&solarpds_store::Store, &Hosted, &str)| {
        let (store, hosted) = (cast.home.server.store(), cast.hosted(&space));
        let (kept, ben) = (std::sync::Mutex::new((store, hosted)), cast.ben.did.clone());
        cast.world.does(CONFIRM_AT, move |asked| {
            let kept = hold(&kept);
            happens(&kept.0, &kept.1, &ben);
            echo(asked)
        });
    };
    meanwhile(|store, hosted, ben| {
        let ben = [Did::new(ben).unwrap()];
        store
            .space_members_remove(hosted, &ben, now() * 1_000_000)
            .unwrap();
    });
    refused(&by_ben(), 400, "SpaceNotFound");
    assert_eq!(cast.told(&space), []);

    let store = cast.home.server.store();
    let member = solarpds_space::Member {
        read: true,
        write: true,
    };
    let ben = [(Did::new(&cast.ben.did).unwrap(), member)];
    store
        .space_members_put(&cast.hosted(&space), &ben, now() * 1_000_000)
        .unwrap();
    meanwhile(|store, hosted, _| {
        store.space_delete(hosted, now() * 1_000_000).unwrap();
    });
    refused(&by_ben(), 400, "SpaceDeleted");
}

/// An address is refused for what it did with the ten seconds it is due, and
/// not because most of the time had gone to other servers before it was asked.
#[test]
fn an_address_that_was_left_no_time_is_not_refused_but_to_be_asked_again() {
    let cast = cast();
    let space = cast.ann.space("open");
    cast.willing("reader.test");
    let refused = |secs_left| {
        let until = Instant::now() + Duration::from_secs(secs_left);
        let mut errand = Errand::own(&cast.home.memory, until);
        let notify = Notify {
            origin: Some(READER.into()),
            token: "secret",
        };
        let said = confirm(&mut errand, SpaceRef::new(&space).unwrap(), &notify);
        said.err().map(|why| (why.status, why.error))
    };
    assert_eq!([refused(11), refused(9)], [None; 2]);
    cast.world.make("reader.test", Ill::Down);
    assert_eq!(refused(11), Some((400, "RegistrationNotConfirmed")));
    assert_eq!(refused(9), Some((503, "ServiceUnavailable")));
    // Whatever it answers is its own doing.
    cast.world.make("reader.test", Ill::Says(500, None));
    assert_eq!(refused(9), Some((400, "RegistrationNotConfirmed")));
}

#[test]
fn an_address_is_told_of_changes_only_once_it_has_said_that_it_wants_to_be() {
    let cast = cast();
    let space = cast.space("open", &by_members(true, true));
    let other = cast.space("other", &by_members(true, true));
    cast.willing("reader.test");
    let ask = |space: &str, endpoint: &str, token: &str| {
        let notify = json!({"endpoint": endpoint, "token": token});
        authorize(&cast.home, space, json!({"notify": notify}))
    };
    cast.world.asked();
    // It is known by its name, in small letters, whatever else is there.
    let reply = ask(&space, "https://Reader.test:443/some/path", "secret");
    // It is told for as long as the credential that it came with is good.
    let ends = claims(&given(&reply))["exp"].as_u64().unwrap() * 1_000_000;
    let store = cast.home.server.store();
    assert_eq!(store.space_listeners(&space, ends - 1).unwrap().len(), 1);
    assert_eq!(store.space_listeners(&space, ends).unwrap().len(), 0);
    let asked = cast.world.first_asked(CONFIRM_AT);
    assert_eq!((asked.how, asked.method), (How::Ask, "POST"));
    assert_eq!((asked.at.as_str(), asked.authorization), (CONFIRM_AT, None));
    let challenge = asked.json["challenge"].as_str().unwrap().to_owned();
    assert_eq!(
        asked.json,
        json!({"space": space, "token": "secret", "challenge": challenge})
    );
    let letters = |c: char| c.is_ascii_lowercase() || ('2'..='7').contains(&c);
    assert!(
        challenge.len() == 26 && challenge.chars().all(letters),
        "{challenge}"
    );
    assert_eq!(cast.told(&space), [(READER.into(), "secret".into())]);

    // Asked again for the same, it is not asked again, nor is it there twice.
    cast.world.make("reader.test", Ill::Down);
    given(&ask(&space, READER, "secret"));
    given(&ask(&space, "https://reader.test/", "secret"));
    assert_eq!(cast.told(&space).len(), 1);
    // For any other it is, each time with another challenge.
    refused(
        &ask(&space, READER, "other"),
        400,
        "RegistrationNotConfirmed",
    );
    refused(
        &ask(&other, READER, "secret"),
        400,
        "RegistrationNotConfirmed",
    );
    cast.world.heal("reader.test");
    cast.world.asked();
    given(&ask(&space, READER, "other"));
    let again = cast.world.first_asked(CONFIRM_AT).json["challenge"].clone();
    assert_ne!(again, json!(challenge));
    assert_eq!(cast.told(&space).len(), 2);
    assert_eq!(cast.told(&other), []);
}

#[test]
fn an_address_that_does_not_say_what_it_was_asked_to_is_not_told_of_anything() {
    let cast = cast();
    let space = cast.space("open", &by_members(true, true));
    let ask = |endpoint: &str| {
        let notify = json!({"endpoint": endpoint, "token": "secret"});
        authorize(&cast.home, &space, json!({"notify": notify}))
    };
    let answers: [(&str, Answer); 9] = [
        ("nothing", |_| says(200, "")),
        ("a page", |_| says(200, "<p>welcome</p>")),
        ("an empty one", |_| says(200, "{}")),
        ("something else", |_| {
            says(200, json!({"challenge": "abcdefghijklmnopqrstuvwxyz"}))
        }),
        ("more than it was asked", |asked| {
            let more = format!("{}!", asked.json["challenge"].as_str().unwrap());
            says(200, json!({"challenge": more}))
        }),
        ("the right thing in a list", |asked| {
            says(200, json!({"challenge": [asked.json["challenge"]]}))
        }),
        ("all it was sent", |asked| says(200, json!([asked.json]))),
        ("the right thing as a refusal", |asked| {
            says(400, json!({"challenge": asked.json["challenge"]}))
        }),
        ("the right thing on the way elsewhere", |asked| {
            says(302, json!({"challenge": asked.json["challenge"]}))
        }),
    ];
    for (what, answer) in answers {
        cast.world.does(CONFIRM_AT, answer);
        let reply = ask(READER);
        assert_eq!(
            reply.error(),
            (400, "RegistrationNotConfirmed".into()),
            "{what}"
        );
        assert_eq!(cast.told(&space), [], "{what}");
    }
    // These are addresses no server of a stranger's may have this one ask at.
    cast.world.asked();
    for endpoint in [
        "http://reader.test",
        "https://reader.test:8443",
        "https://someone@reader.test",
        "https://reader.test/?to=else",
        "https://reader.test/#else",
        "https://127.0.0.1",
        "https://localhost",
        "https://[::1]/",
        "did:web:reader.test",
    ] {
        let reply = ask(endpoint);
        assert_eq!(
            reply.error(),
            (400, "RegistrationNotConfirmed".into()),
            "{endpoint}"
        );
    }
    assert_eq!(cast.world.asked().len(), 0);
}

#[test]
fn a_reader_that_is_refused_is_told_of_nothing_more() {
    let cast = cast();
    let app = app(&cast.world, "app.example.com", 1);
    let space = cast.space("members", &by_members(false, false));
    cast.willing("reader.test");
    let by = |person: &Person, token: &str| {
        let delegation = sent(person, &space, json!({}));
        let more = json!({"delegationToken": delegation, "notify": notify(token)});
        authorize(&cast.home, &space, more)
    };
    given(&by(&cast.ben, "one"));
    given(&by(&cast.ben, "two"));
    // Who is not let in cannot take another's place away without its secret.
    refused(&by(&cast.cat, "three"), 400, "SpaceNotFound");
    assert_eq!(cast.told(&space).len(), 2);
    // Nor does a request that is no good do anything.
    let more = json!({"delegationToken": "nonsense", "notify": notify("one")});
    let reply = authorize(&cast.home, &space, more);
    refused(&reply, 400, "InvalidDelegationToken");
    assert_eq!(cast.told(&space).len(), 2);

    let store = cast.home.server.store();
    let (hosted, ben) = (cast.hosted(&space), Did::new(&cast.ben.did).unwrap());
    store
        .space_members_remove(&hosted, &[ben], now() * 1_000_000)
        .unwrap();
    refused(&by(&cast.ben, "one"), 400, "SpaceNotFound");
    assert_eq!(cast.told(&space), [(READER.into(), "two".into())]);
    // The same where it is the app that may not.
    let policy = only(by_members(true, true), &[&app]).to_string();
    let policy = Policy::read(&from_json(policy.as_bytes()).unwrap()).unwrap();
    store
        .space_update(&hosted, &policy, now() * 1_000_000)
        .unwrap();
    refused(&by(&cast.ben, "two"), 400, "AppNotAuthorized");
    assert_eq!(cast.told(&space), []);
}

/// An app has one address and one secret for a space, whomever it asks for. So
/// somebody whom it opens the space for and who is not let in asks with the
/// registration of whoever is.
#[test]
fn whoever_is_refused_leaves_alone_what_somebody_else_was_given() {
    let cast = cast();
    let space = cast.space("closed", &by_members(false, false));
    cast.willing("reader.test");
    let ask = |space: &str, person: Option<&Person>| {
        let mut more = json!({"notify": notify("one")});
        if let Some(person) = person {
            more["delegationToken"] = sent(person, space, json!({})).into();
        }
        authorize(&cast.home, space, more)
    };
    let there = [(READER.to_owned(), "one".to_owned())];
    given(&ask(&space, Some(&cast.ben)));
    // Somebody who is nobody there, and somebody who does not say who they are.
    for nobody in [Some(&cast.cat), None] {
        refused(&ask(&space, nobody), 400, "SpaceNotFound");
        assert_eq!(cast.told(&space), there);
    }
    // One made for whoever did not say who they are is not taken away by who
    // does, and is by the next who does not: they are not to be told apart.
    let open = cast.space("open", &by_members(true, false));
    given(&ask(&open, None));
    let closed = by_members(false, false).to_string();
    let closed = Policy::read(&from_json(closed.as_bytes()).unwrap()).unwrap();
    let store = cast.home.server.store();
    store
        .space_update(&cast.hosted(&open), &closed, now() * 1_000_000)
        .unwrap();
    refused(&ask(&open, Some(&cast.cat)), 400, "SpaceNotFound");
    assert_eq!(cast.told(&open), there);
    refused(&ask(&open, None), 400, "SpaceNotFound");
    assert_eq!(cast.told(&open), []);
}

/// Registers services straight in the store, by what `who` says of each.
fn fill(cast: &Cast, space: &str, how_many: usize, who: impl Fn(usize) -> String) {
    let (store, hosted) = (cast.home.server.store(), cast.hosted(space));
    for at in 0..how_many {
        let listener = Listener {
            endpoint: "https://filler.test",
            token: &format!("{}-{at}", who(at)),
            who: &who(at),
            expires_micros: (now() + 600) * 1_000_000,
        };
        store
            .space_listen(&hosted, listener, now() * 1_000_000)
            .unwrap();
    }
}

#[test]
fn a_space_tells_so_many_and_no_more_and_nobody_takes_all_the_places() {
    let cast = cast();
    let space = cast.space("open", &by_members(true, true));
    cast.willing("reader.test");
    let named = |person: &Person, token: &str| {
        let delegation = sent(person, &space, json!({}));
        let more = json!({"delegationToken": delegation, "notify": notify(token)});
        authorize(&cast.home, &space, more)
    };
    let unnamed = |network: usize, token: &str| {
        authorize_from(
            &cast.home,
            network,
            &space,
            json!({"notify": notify(token)}),
        )
    };
    let full = |reply: &Reply| {
        refused(reply, 400, "RegistrationNotConfirmed");
        let said = reply.json()["message"].as_str().unwrap().to_owned();
        assert!(said.contains("as many"), "{said}");
    };
    // Each has four, by who sent them, or by their network if nobody did.
    for at in 0..4 {
        given(&named(&cast.ben, &format!("ben-{at}")));
        given(&unnamed(1, &format!("network-{at}")));
    }
    full(&named(&cast.ben, "ben-4"));
    full(&unnamed(1, "network-4"));
    // One of the four is renewed all the same.
    given(&named(&cast.ben, "ben-0"));
    given(&unnamed(2, "another"));

    // Those who do not say who they are leave places for those who do.
    fill(&cast, &space, 48 - 5, |at| format!("203.0.113.{at}"));
    full(&unnamed(3, "a third"));
    given(&named(&cast.cat, "cat"));
    fill(&cast, &space, 64 - 4 - 48 - 1, |at| {
        format!("did:web:{at}.filler.test")
    });
    assert_eq!(cast.told(&space).len(), 64);
    full(&named(&cast.bea, "bea"));
    assert_eq!(cast.told(&space).len(), 64);
    // Without a wish to be told they are let in all the same.
    let delegation = sent(&cast.bea, &space, json!({}));
    given(&authorize(
        &cast.home,
        &space,
        json!({"delegationToken": delegation}),
    ));
    // And when the time of one is over there is room.
    cast.home.set_clock(now() + 610);
    let later = json!({"iat": now() + 612, "exp": now() + 672});
    let delegation = sent(&cast.bea, &space, later);
    let more = json!({"delegationToken": delegation, "notify": notify("bea")});
    given(&authorize(&cast.home, &space, more));
}

#[test]
fn while_nothing_is_written_readers_are_let_in_and_stay_but_nobody_new_is_told() {
    let cast = cast();
    let space = cast.space("open", &by_members(true, true));
    cast.willing("reader.test");
    let ask = |token: &str| authorize(&cast.home, &space, json!({"notify": notify(token)}));
    given(&ask("known"));
    let store = cast.home.server.store();
    let made = now() * 1_000_000;
    cast.world.asked();
    for state in [PowerState::WindingDown, PowerState::Asleep] {
        store.set_power(state, Some(1234), made).unwrap();
        given(&authorize(&cast.home, &space, json!({})));
        given(&ask("known"));
        let reply = ask("new");
        refused(&reply, 503, "ServiceUnavailable");
        assert_eq!(reply.header("retry-after"), Some("1234"));
        // An address that would never be asked is no better later.
        let never = json!({"notify": {"endpoint": "http://reader.test", "token": "x"}});
        refused(
            &authorize(&cast.home, &space, never),
            400,
            "RegistrationNotConfirmed",
        );
    }
    assert_eq!(cast.world.asked().len(), 0);
    store.set_power(PowerState::Awake, None, made).unwrap();
    given(&ask("new"));

    // Writes may close while the address is asked.
    let power = std::sync::Mutex::new(store);
    cast.world.does(CONFIRM_AT, move |asked| {
        hold(&power)
            .set_power(PowerState::WindingDown, Some(77), now() * 1_000_000)
            .unwrap();
        echo(asked)
    });
    let reply = ask("newer");
    refused(&reply, 503, "ServiceUnavailable");
    assert_eq!(reply.header("retry-after"), Some("77"));
}

#[test]
fn a_reader_that_cannot_be_written_down_is_given_no_credential() {
    let cast = cast();
    let space = cast.space("open", &by_members(true, true));
    cast.willing("reader.test");
    let db = rusqlite::Connection::open(&cast.home.server.path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON space_listener
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;",
    )
    .unwrap();
    // It would take what it has for all there is, and never hear of more.
    let ask = |more| authorize(&cast.home, &space, more);
    let more = json!({"notify": notify("secret")});
    refused(&ask(more.clone()), 500, "InternalServerError");
    given(&ask(json!({})));
    db.execute_batch("DROP TRIGGER full").unwrap();
    given(&ask(more));
    assert_eq!(cast.told(&space).len(), 1);
}

#[test]
fn a_restart_forgets_no_reader_and_lets_no_used_token_in() {
    let mut cast = cast();
    let space = cast.space("members", &by_members(false, false));
    cast.willing("reader.test");
    // A token from the second the server started in would be refused by it, and
    // that second is reckoned in whole ones, so it can come out one too late.
    std::thread::sleep(Duration::from_millis(2100));
    let fresh = || sent(&cast.ben, &space, json!({"iat": now()}));
    let with = |home: &Here, token: &str| {
        let more = json!({"delegationToken": token, "notify": notify("secret")});
        authorize(home, &space, more)
    };
    let used = fresh();
    let mut syncer = Syncer::new(7);
    syncer.credential = given(&with(&cast.home, &used));
    cast.home.server.restart();
    refused(&with(&cast.home, &used), 400, "InvalidDelegationToken");
    // What was given before is good, and who is told of changes still is.
    let target = format!("com.atproto.space.listWriters?space={space}");
    let reply = syncer.read_host(&cast.home.server, &cast.ann, &target);
    assert_eq!(reply.status, 200, "{}", reply.text());
    cast.world.make("reader.test", Ill::Down);
    given(&with(&cast.home, &sent(&cast.ben, &space, json!({}))));
    assert_eq!(cast.told(&space).len(), 1);
}

#[test]
fn a_reader_learns_with_its_credential_how_far_the_space_has_come() {
    let cast = cast();
    let space = cast.space("open", &by_members(true, true));
    cast.willing("reader.test");
    for more in [json!({}), json!({"notify": notify("one")})] {
        let reply = authorize(&cast.home, &space, more);
        given(&reply);
        assert_eq!(reply.json().get("spaceRev"), None);
    }
    let note = json!({"$type": "com.example.note", "text": "hello"});
    cast.home
        .server
        .write(&cast.ann, &space, "com.example.note/one", &note);
    let rev = cast.hosted(&space).rev.unwrap().to_string();
    for more in [
        json!({}),
        json!({"notify": notify("one")}),
        json!({"notify": notify("two")}),
    ] {
        let reply = authorize(&cast.home, &space, more);
        given(&reply);
        assert_eq!(reply.json()["spaceRev"], json!(rev));
    }
}

/// One who may read what the host of a space of Ann's has.
fn reader(cast: &Cast, space: &str) -> Syncer {
    let mut syncer = Syncer::new(7);
    let token = sent(&cast.ann, space, json!({}));
    given(&syncer.authorize(&cast.home.server, space, json!({"delegationToken": token})));
    syncer
}

/// Whoever may write in a space can make the names in its list as long as a DID
/// can be, and dozens can ask for it at once. So a page ends when it is long,
/// whatever the reader asked for, and the next goes on from there.
#[test]
fn a_page_of_writers_with_long_names_ends_before_it_has_all_that_were_asked_for() {
    for (case, fill) in [("long", 2_000), ("short", 32)] {
        let cast = cast();
        let space = cast.space(case, &by_members(true, true));
        let db = rusqlite::Connection::open(&cast.home.server.path).unwrap();
        db.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
             INSERT INTO space_writer (space, did, repo_rev, data, space_rev)
             SELECT space.id, substr('did:web:' || printf('%04d', i) || printf('%.*c', ?2, 'a'), 1, ?2),
                    1, zeroblob(32), i FROM n JOIN space ON space.uri = ?1",
            (&space, fill),
        )
        .unwrap();
        let syncer = reader(&cast, &space);
        let (mut names, mut pages, mut cursor) = (Vec::new(), 0, String::new());
        while names.len() < 1000 {
            let target = format!("com.atproto.space.listWriters?space={space}&limit=1000{cursor}");
            let reply = syncer.read_host(&cast.home.server, &cast.ann, &target);
            let size = reply.text().len();
            assert!(size < PAGE_BYTES + 2_500, "{size}");
            let page = reply.json();
            for writer in page["repos"].as_array().unwrap() {
                names.push(writer["repo"].as_str().unwrap()[8..12].to_owned());
            }
            cursor = format!("&cursor={}", page["cursor"].as_str().unwrap());
            pages += 1;
        }
        let all: Vec<String> = (1..=1000).map(|n| format!("{n:04}")).collect();
        assert_eq!(names, all);
        // A thousand ordinary ones are one page, as they are elsewhere.
        assert_eq!(pages == 1, case == "short", "{pages}");
    }
}

#[test]
fn the_writers_of_a_space_come_a_page_at_a_time_those_who_were_put_out_included() {
    let cast = cast();
    let space = cast.space("open", &by_members(true, true));
    let syncer = reader(&cast, &space);
    let list = |more: &str| {
        let target = format!("com.atproto.space.listWriters?space={space}{more}");
        syncer.read_host(&cast.home.server, &cast.ann, &target)
    };
    assert_eq!(list("").json(), json!({"repos": []}));

    let store = cast.home.server.store();
    let made = now() * 1_000_000;
    let mut revs = Vec::new();
    let dan = Person::new("dan", "away.test");
    for (at, who) in [&dan, &cast.bea, &cast.cat].into_iter().enumerate() {
        let rev = Tid::from_parts(made - 1_000_000, at as u16 + 1).unwrap();
        let (did, data) = (Did::new(&who.did).unwrap(), [at as u8 + 1; 32]);
        let step = store
            .space_wrote(&cast.hosted(&space), None, did, rev, &data, made)
            .unwrap()
            .unwrap();
        revs.push((who, rev, data, step.rev));
    }
    let wrote = |at: usize| {
        let (who, rev, data, space_rev) = &revs[at];
        json!({
            "$type": "com.atproto.space.defs#repoWrite",
            "repo": who.did,
            "repoRev": rev.to_string(),
            "data": {"$bytes": bytes(data)},
            "spaceRev": space_rev.to_string(),
        })
    };
    let last = |at: usize| revs[at].3.to_string();
    assert_eq!(
        list("").json(),
        json!({"repos": [wrote(0), wrote(1), wrote(2)], "cursor": last(2)})
    );
    assert_eq!(
        list("&limit=2").json(),
        json!({"repos": [wrote(0), wrote(1)], "cursor": last(1)})
    );
    assert_eq!(
        list(&format!("&limit=2&cursor={}", last(1))).json(),
        json!({"repos": [wrote(2)], "cursor": last(2)})
    );
    let end = format!("&cursor={}", last(2));
    assert_eq!(list(&end).json(), json!({"repos": []}));

    // Whoever is put out is last on the list, with nothing of what they had.
    let bea = Did::new(&cast.bea.did).unwrap();
    let step = store
        .space_writer_remove(&cast.hosted(&space), bea, made)
        .unwrap()
        .unwrap();
    let removed = json!({
        "$type": "com.atproto.space.defs#repoRemoved",
        "repo": cast.bea.did,
        "spaceRev": step.rev.to_string(),
    });
    assert_eq!(
        list(&end).json(),
        json!({"repos": [removed], "cursor": step.rev.to_string()})
    );
    assert_eq!(
        list("").json(),
        json!({"repos": [wrote(0), wrote(2), removed], "cursor": step.rev.to_string()})
    );

    // What is no revision is gone by as text, as the reference does.
    let all = list("").json();
    for (cursor, expected) in [
        ("", all.clone()),
        ("0", all.clone()),
        (&last(0)[..5], all),
        ("nonsense", json!({"repos": []})),
        ("zzzzzzzzzzzzz", json!({"repos": []})),
    ] {
        assert_eq!(
            list(&format!("&cursor={cursor}")).json(),
            expected,
            "{cursor}"
        );
    }
    for wrong in ["&limit=0", "&limit=1001", "&limit=x"] {
        assert_eq!(
            list(wrong).error(),
            (400, "InvalidRequest".into()),
            "{wrong}"
        );
    }
}

/// Bytes as JSON has them.
fn bytes(bytes: &[u8]) -> String {
    let text = crate::space_support::syncer::base64(bytes);
    text.trim_end_matches('=').to_owned()
}

#[test]
fn only_a_credential_for_the_space_shows_who_writes_in_it() {
    let cast = cast();
    let space = cast.space("open", &by_members(true, true));
    let other = cast.space("other", &by_members(true, true));
    let syncer = reader(&cast, &space);
    let list = |space: &str, headers: &str| {
        let target = format!("com.atproto.space.listWriters?space={space}");
        cast.home.server.ask("GET", &target, headers, "")
    };
    let shown = syncer.headers(&cast.ann.did);
    assert_eq!(list(&space, &shown).status, 200);
    assert_eq!(list(&space, "").error(), (401, "MissingJwt".into()));
    assert_eq!(
        list(&other, &shown).error(),
        (400, "InvalidCredential".into())
    );
    // It outlives the space, and then finds nothing.
    let store = cast.home.server.store();
    store
        .space_delete(&cast.hosted(&space), now() * 1_000_000)
        .unwrap();
    assert_eq!(list(&space, &shown).error(), (400, "SpaceNotFound".into()));
}

#[test]
fn a_key_a_space_is_named_by_can_be_anything_a_key_can_be() {
    // An app is asked about a space by its whole reference, and a key may have
    // in it what means something else in a query.
    let cast = cast();
    let skey = "a:b~c.d_e-f";
    assert!(RecordKey::new(skey).is_ok());
    let space = cast.space(skey, &managed(MANAGER));
    cast.manager_says(|_| may(true));
    given(&authorize(&cast.home, &space, json!({})));
    let asked = cast.world.first_asked(CHECK).at;
    assert!(asked.ends_with("%2Fa%3Ab~c.d_e-f"), "{asked}");
}
