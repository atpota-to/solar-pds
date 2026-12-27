//! The world the tests of spaces are run in, held to what they take from it:
//! that servers reach each other in it, that it fails when it is told to,
//! and that whoever keeps a copy of a space in it signs and checks as they
//! would anywhere.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use serde_json::{Value, json};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{Ask, Outside, Trouble, Wanted};
use solarpds_syntax::{Did, SpaceRef};
use space_support::oauth::{Client, Reply, claims, form};
use space_support::syncer::{Mac, Syncer, shared_secret};
use space_support::{
    How, Ill, Person, Server, Session, World, by_members, other_signature, patience, start, way,
};
use std::time::{Duration, Instant};

/// Has a server read an app's document at `url`, as anyone can by naming it,
/// and gives what the app is told.
fn sent_to(by: &Server, url: &str) -> Reply {
    let app = Client {
        id: url.into(),
        ..Client::public(9)
    };
    let form = form(&[
        ("client_id", url),
        ("response_type", "code"),
        ("redirect_uri", &app.redirect_uri),
        ("scope", "atproto"),
        ("state", "the state"),
        ("code_challenge", &app.challenge()),
        ("code_challenge_method", "S256"),
    ]);
    let nobody = Session {
        server: by,
        app: &app,
        access: String::new(),
    };
    let kind = "Content-Type: application/x-www-form-urlencoded\r\n";
    nobody.call("POST", "/oauth/par", kind, &form)
}

#[test]
fn servers_reach_each_other_by_name_and_what_they_ask_is_kept() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let ben = Person::new("ben", "two.test");
    let one = start(&world, "one.test", &[&ann]);
    let two = start(&world, "two.test", &[&ben]);
    // Each has its own people, whom everyone can look up.
    let soon = || Instant::now() + patience();
    for (from, to, person) in [(&one, &two, &ben), (&two, &one, &ann)] {
        let way = way(&world, &from.host);
        let did = &person.did;
        let url = format!(
            "https://{}/xrpc/com.atproto.repo.describeRepo?repo={did}",
            to.host
        );
        let there = way.get_for_spaces(&url, Wanted::Identity, soon()).unwrap();
        let there: Value = serde_json::from_slice(&there).unwrap();
        assert_eq!(there["didDoc"], person.document());
        let known = way.get(&person.at(), Wanted::Identity, soon()).unwrap();
        let known: Value = serde_json::from_slice(&known).unwrap();
        assert_eq!(known, person.document());
        // Nobody has the other's, and that is an answer too.
        let own = url.replace(&to.host, &from.host);
        let missing = way.get_for_spaces(&own, Wanted::Identity, soon());
        assert_eq!(missing, Err(Trouble::Status(400)));
        let asked = world.asked();
        let how: Vec<_> = asked.iter().map(|asked| asked.how).collect();
        assert_eq!(how, [How::GetForSpace, How::Get, How::GetForSpace]);
        assert_eq!(
            (asked[0].by.as_str(), &asked[0].at),
            (from.host.as_str(), &url)
        );
    }
    // One asks another something with a head and a body.
    let ask = Ask {
        method: "POST",
        url: "https://two.test/xrpc/com.atproto.server.createSession",
        authorization: Some("Bearer nothing"),
        headers: &[],
        json: br#"{"identifier": "nobody.two.test", "password": "x"}"#,
    };
    let told = way(&world, "one.test").ask(&ask, soon()).unwrap();
    assert_eq!(told.status, 401, "{:?}", String::from_utf8(told.body));
    let asked = world.first_asked("https://two.test/xrpc/com.atproto.server");
    assert_eq!((asked.how, asked.method), (How::Ask, "POST"));
    assert_eq!(asked.authorization.as_deref(), Some("Bearer nothing"));
    assert_eq!(asked.json["identifier"], "nobody.two.test");
}

#[test]
fn an_illness_is_what_the_other_server_sees_until_it_is_healed() {
    let world = World::new();
    let _two = start(&world, "two.test", &[]);
    let one = way(&world, "one.test");
    let ask = |until: Instant| {
        let ask = Ask {
            method: "GET",
            url: "https://two.test/xrpc/_health",
            authorization: None,
            headers: &[],
            json: b"",
        };
        one.ask(&ask, until)
    };
    let soon = || Instant::now() + patience();
    assert_eq!(ask(soon()).unwrap().status, 200);
    world.make("two.test", Ill::Says(429, Some(30)));
    let told = ask(soon()).unwrap();
    assert_eq!((told.status, told.retry_after), (429, Some(30)));
    let get = one.get("https://two.test/xrpc/_health", Wanted::Keys, soon());
    assert_eq!(get, Err(Trouble::Status(429)));
    world.make("two.test", Ill::Down);
    assert!(matches!(ask(soon()), Err(Trouble::Unreachable(_))));
    // What is slow is waited for as long as there is time, and no longer.
    let slow = Duration::from_millis(200);
    world.make("two.test", Ill::Slow(slow));
    let began = Instant::now();
    assert_eq!(ask(soon()).unwrap().status, 200);
    assert!(began.elapsed() >= slow);
    let began = Instant::now();
    let gone = ask(began + slow / 4);
    assert!(matches!(gone, Err(Trouble::Unreachable(_))));
    assert!(began.elapsed() < slow);
    world.heal("two.test");
    assert_eq!(ask(soon()).unwrap().status, 200);
}

/// A server asks for an app's document as it does with any other way out.
#[test]
fn a_server_of_this_world_has_it_for_its_network() {
    let world = World::new();
    let one = start(&world, "one.test", &[]);
    let at = "https://app.example.com/client.json";
    let app = Client::public(1);
    app.publish_for_spaces(&world, "atproto");
    let well = sent_to(&one, at);
    assert_eq!(well.status, 201, "{}", well.text());
    let asked = world.first_asked(at);
    assert_eq!((asked.by.as_str(), asked.how), ("one.test", How::Get));
    // What was read is remembered, so this is asked for under another name.
    world.make("app.example.com", Ill::Says(503, None));
    let ill = sent_to(&one, "https://app.example.com/other.json");
    assert_eq!(ill.error().1, "invalid_client_metadata");
    assert!(ill.text().contains("503"), "{}", ill.text());
}

#[test]
fn people_sign_in_on_each_server_and_only_there() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let ben = Person::new("ben", "two.test");
    let one = start(&world, "one.test", &[&ann]);
    let two = start(&world, "two.test", &[&ben]);
    let (first, second) = (Client::public(1), Client::public(2));
    let scope = "atproto transition:generic";
    let ann_in = one.sign_in(&ann, &first, scope);
    let ben_in = two.sign_in(&ben, &second, scope);
    for (session, person) in [(&ann_in, &ann), (&ben_in, &ben)] {
        let who = session.get("com.atproto.server.getSession");
        assert_eq!(who.json()["did"], person.did.as_str(), "{}", who.text());
        let token = claims(&session.access);
        assert_eq!(token["sub"], person.did.as_str());
    }
    // A session is no good on the other server.
    let moved = Session {
        server: &two,
        app: &first,
        access: ann_in.access.clone(),
    };
    assert_eq!(moved.get("com.atproto.server.getSession").status, 401);
    let phone = one.app_password(&ann);
    let who = one.ask("GET", "com.atproto.server.getSession", &phone, "");
    assert_eq!(who.json()["did"], ann.did.as_str());
}

/// The proposal's vector for the key two sides agree on, as the reference
/// makes it from these two keys.
#[test]
fn both_sides_agree_on_the_key_the_reference_has() {
    let key = |byte: u8| SigningKey::from_bytes(Curve::P256, &[byte; 32]).unwrap();
    let agreed = shared_secret(&key(0x51), &key(0x41));
    let hex: String = agreed.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        hex,
        "8a44a3d0462b8627731050caa59f093600587525003f4a2264dae9eb5ec27b89"
    );
}

#[test]
fn a_syncer_signs_for_one_audience_and_takes_no_mac_but_the_authors() {
    let ann = Person::new("ann", "one.test");
    let ben = Person::new("ben", "two.test");
    let space = format!("at:space/{}/com.example.group/self", ann.did);
    let mut syncer = Syncer::new(1);
    syncer.forge(&ann, &space, json!({}));
    // The signature is over the line that names the audience and the one
    // that has the credential.
    let lines = syncer.headers(&ben.did);
    let line = |name: &str| {
        let line = lines
            .split("\r\n")
            .filter_map(|line| line.split_once(": "))
            .find(|(own, _)| *own == name);
        line.unwrap().1.to_owned()
    };
    let base = format!(
        "\"authorization\": {}\n\"atproto-space-audience\": {}\n\"@signature-params\": {}",
        line("Authorization"),
        ben.did,
        line("Signature-Input").strip_prefix("sig=").unwrap()
    );
    let signature = line("Signature");
    let signature = signature.strip_prefix("sig=:").unwrap();
    let signature = signature.strip_suffix(':').unwrap();
    let signature = signature.trim_end_matches('=').replace('+', "-");
    let signature = solarpds_repo::token::from_base64url(&signature.replace('/', "_")).unwrap();
    let secret = p256::SecretKey::from_slice(&syncer.key.to_bytes()).unwrap();
    let key = VerifyingKey::from(secret.public_key());
    let signature = Signature::from_slice(&signature).unwrap();
    key.verify(base.as_bytes(), &signature).unwrap();
    assert!(
        key.verify(base.replace(&ben.did, &ann.did).as_bytes(), &signature)
            .is_err()
    );

    // A MAC is taken for what it is over and from whom, and for nothing else.
    let over = format!(r#"ver=1, repo="{}", space="{space}""#, ben.did);
    let answer = |headers| Reply {
        status: 200,
        headers,
        body: Vec::new(),
    };
    let good = syncer.answer(&ben, Mac::Commit, &over);
    let checked = syncer.check(&answer(good.clone()), &ben, Mac::Commit);
    assert_eq!(checked, Ok(over));
    assert!(
        syncer
            .check(&answer(good.clone()), &ann, Mac::Commit)
            .is_err()
    );
    assert!(
        syncer
            .check(&answer(good.clone()), &ben, Mac::Record)
            .is_err()
    );
    let other = Syncer::new(2);
    assert!(
        other
            .check(&answer(good.clone()), &ben, Mac::Commit)
            .is_err()
    );
    for at in 0..good.len() {
        let mut without = good.clone();
        without.remove(at);
        assert!(syncer.check(&answer(without), &ben, Mac::Commit).is_err());
    }
    let mut changed = good;
    changed[0].1 = changed[0].1.replace("ver=1", "ver=2");
    assert!(syncer.check(&answer(changed), &ben, Mac::Commit).is_err());
}

#[test]
fn a_space_and_a_record_are_put_where_the_store_finds_them() {
    let world = World::new();
    let ann = Person::new("ann", "one.test");
    let ben = Person::new("ben", "one.test");
    let one = start(&world, "one.test", &[&ann, &ben]);
    let (room, elsewhere) = (ann.space("room"), Person::new("cat", "two.test").space("x"));
    let policy = by_members(true, false);
    one.keep_space(&ann, &room, &policy, &[(&ben, true, true)]);
    let store = one.store();
    let hosted = store.hosted_space(SpaceRef::new(&room).unwrap()).unwrap();
    let hosted = hosted.unwrap();
    assert_eq!(
        (hosted.account.did.as_str(), hosted.rev),
        (ann.did.as_str(), None)
    );
    let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
    assert_eq!(hosted.policy().unwrap().json(), policy);
    let member = |did: &str| store.space_member(&hosted, Did::new(did).unwrap()).unwrap();
    assert!(member(&ben.did).unwrap().write);
    assert!(member(&ann.did).is_none());

    // Nobody has a repo anywhere until something is written.
    let head = |person: &Person, space: &str| {
        let account = one.account(person);
        store
            .space_head(&account, SpaceRef::new(space).unwrap())
            .unwrap()
    };
    for space in [&room, &elsewhere] {
        assert!(
            head(&ann, space).is_none() && head(&ben, space).is_none(),
            "{space}"
        );
    }
    let note = json!({"$type": "com.example.note", "text": "hello"});
    for space in [&room, &elsewhere] {
        let rev = one.write(&ben, space, "com.example.note/one", &note);
        assert_eq!(head(&ben, space).unwrap().rev.to_string(), rev);
    }
    assert!(head(&ann, &room).is_none());
}

#[test]
fn a_message_has_two_signatures_and_each_is_the_others_other() {
    for curve in [Curve::K256, Curve::P256] {
        let key = SigningKey::from_bytes(curve, &[7; 32]).unwrap();
        let low = key.sign(b"hello");
        let high = other_signature(curve, &low);
        assert_ne!(low, high);
        assert_eq!(low[..32], high[..32]);
        assert_eq!(other_signature(curve, &high), low);
        // The one everyone makes is the lower half's.
        assert!(low[32] < 0x80 && high[32] >= 0x7f, "{curve:?}");
        assert!(key.public().verify(b"hello", &low).is_ok());
        assert!(key.public().verify(b"hello", &high).is_err());
    }
}
