//! What writers elsewhere are asked after a sleep, by what a server that has
//! their repo makes of it, and what comes of each answer.

use super::super::round::tests::{
    CHECK, LATEST, READER, Two, after, asked_at, hosted, is_at, managed, refuses, rests, says,
    settle, two, updates, writers,
};
use super::*;
use crate::oauth_support::{claims, now};
use crate::space_support::{Asked, Ill, send, until};
use serde_json::{Value as Json, json};
use std::sync::{Arc, Mutex};

/// Starts Ann's server again, and waits until it has asked everybody.
fn again(two: &mut Two) {
    two.world.asked();
    two.home.restart();
    settle(&two.home);
    rests(&two.home);
}

#[test]
fn a_server_like_this_one_takes_the_question_for_what_it_is() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 1);
    // The server that has his repo checks what it is shown as it does for
    // whoever keeps a copy. What it would answer is made up: that it is there
    // to read, and with a MAC.
    let address = two.away.server.address;
    let (space, ben) = (two.space.clone(), two.ben.did.clone());
    let said = Arc::new(Mutex::new(Vec::new()));
    let own = said.clone();
    two.world.does(LATEST, move |asked: &Asked| {
        let mut headers = format!(
            "Authorization: {}\r\n",
            asked.authorization.clone().unwrap()
        );
        for (name, value) in &asked.headers {
            headers += &format!("{name}: {value}\r\n");
        }
        let path =
            format!("/xrpc/com.atproto.space.testWhoReads?space={space}&repo={ben}&mac=commit");
        let reply = send(address, "away.test", "GET", &path, &headers, "");
        own.lock().unwrap().push((reply.status, reply.text()));
        says(503, "")
    });
    again(&mut two);
    let said = said.lock().unwrap();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].0, 200, "{}", said[0].1);
    let who: Json = serde_json::from_str(&said[0].1).unwrap();
    assert_eq!(who, json!({"syncer": true, "account": two.ben.did}));
    let asked = asked_at(&two.world, LATEST).remove(0);
    let query = asked.at.split_once('?').unwrap().1;
    let of = |text: &str| text.replace(':', "%3A").replace('/', "%2F");
    assert_eq!(
        query,
        format!("space={}&repo={}", of(&two.space), of(&two.ben.did))
    );
    // The credential is for this one question.
    let credential = asked.authorization.unwrap();
    let claims = claims(credential.split_once(' ').unwrap().1);
    assert_eq!(
        (&claims["iss"], &claims["sub"]),
        (&json!(two.ann.did), &json!(two.space))
    );
    let lasts = claims["exp"].as_u64().unwrap() - claims["iat"].as_u64().unwrap();
    assert_eq!(lasts, LASTS_SECS);
    // Nothing came of it, and he is not asked again before the next start.
    let there = writers(&two.home, &two.space);
    assert_eq!(there, [(two.ben.did.clone(), known.to_string())]);
    after(&two.home, 60 * 60 * 1000);
    assert_eq!(asked_at(&two.world, LATEST).len(), 0);
}

#[test]
fn only_an_answer_that_is_newer_and_about_this_repo_is_taken() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 100);
    two.listen("secret");
    two.world.put(READER, "");
    settle(&two.home);
    let at = |micros: u64| Tid::from_parts(known.timestamp_micros() + micros, 0).unwrap();
    let good = |rev: Tid| {
        json!({"commit": {
            "ver": 1,
            "space": two.space,
            "repo": two.ben.did,
            "rev": rev.to_string(),
            "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk="},
        }})
    };
    let with = |name: &str, value: Json| {
        let mut good = good(at(5));
        good["commit"][name] = value;
        good.to_string()
    };
    let far = Tid::from_parts((now() + 3600) * 1_000_000, 0).unwrap();
    let wrong = [
        (200, good(known).to_string()),
        (200, good(Tid::from_parts(5, 0).unwrap()).to_string()),
        (200, with("space", two.ann.space("b").into())),
        (200, with("repo", two.bea.did.clone().into())),
        (200, with("rev", "yesterday".into())),
        (200, with("rev", far.to_string().into())),
        (200, with("data", "CQkJ".into())),
        (200, with("data", json!({"$bytes": "CQkJ"}))),
        (200, json!({"commit": null}).to_string()),
        (200, "{".into()),
        (404, good(at(5)).to_string()),
        (302, good(at(5)).to_string()),
        (503, good(at(5)).to_string()),
    ];
    let want = [(two.ben.did.clone(), known.to_string())];
    for (status, body) in &wrong {
        two.world.say(LATEST, *status, None, body.clone());
        again(&mut two);
        let asked = two.world.asked();
        let there = asked.iter().filter(|asked| asked.at.starts_with(LATEST));
        assert_eq!(there.count(), 1, "{status} {body}");
        assert!(asked.iter().all(|asked| asked.at != READER), "{body}");
        assert_eq!(writers(&two.home, &two.space), want, "{status} {body}");
    }
    is_at(&two, at(5));
    again(&mut two);
    let want = [(two.ben.did.clone(), at(5).to_string())];
    assert_eq!(writers(&two.home, &two.space), want);
    // Whoever listens hears of it like of any other.
    let told = updates(&asked_at(&two.world, READER));
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["repoRev"], at(5).to_string());
}

#[test]
fn who_is_not_there_to_ask_is_passed_over() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 1);
    // Someone whose server is down, someone nobody knows, and Ben last.
    let down = crate::space_support::Person::new("down", "down.test");
    down.publish(&two.world);
    two.world.make("down.test", Ill::Down);
    two.hears_of(&down.did, 2);
    two.hears_of("did:web:nobody.test", 3);
    // And more than are taken from the store at once.
    for n in 0..40 {
        two.hears_of(&format!("did:web:n{n}.test"), 4 + n);
    }
    let newer = Tid::from_parts(known.timestamp_micros() + 5, 0).unwrap();
    is_at(&two, newer);
    again(&mut two);
    let asked = two.world.asked();
    let count = |at: &str| {
        asked
            .iter()
            .filter(|asked| asked.at.starts_with(at))
            .count()
    };
    assert_eq!(count("https://down.test/"), 1);
    assert_eq!(count(LATEST), 1);
    for n in 0..40 {
        assert_eq!(count(&format!("https://n{n}.test/")), 1, "{n}");
    }
    let there = writers(&two.home, &two.space);
    assert!(there.contains(&(two.ben.did.clone(), newer.to_string())));
    assert_eq!(there.len(), 43, "nobody is out for not being there");
}

/// One that has never heard of the question is there all the same, and hears
/// what it is owed. One that cannot answer now is not asked for the next
/// writer it has, unless it says that this is about the first.
#[test]
fn a_server_that_does_not_know_the_question_is_not_left_alone_for_it() {
    for (answer, times) in [
        (says(501, ""), 2),
        (says(404, ""), 2),
        (says(503, ""), 1),
        (says(429, ""), 1),
        (refuses(503, "ServiceUnavailable"), 2),
        (refuses(429, "RateLimitExceeded"), 1),
    ] {
        let mut two = two();
        two.hears_of(&two.ben.did, 1);
        two.hears_of(&two.bea.did, 2);
        let said = answer.clone();
        two.world.does(LATEST, move |_| said.clone());
        again(&mut two);
        let asked = two.world.asked();
        let asked = asked.iter().filter(|asked| asked.at.starts_with(LATEST));
        assert_eq!(asked.count(), times, "{answer:?}");
    }
}

#[test]
fn nobody_is_asked_for_an_authority_that_has_left() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 1);
    is_at(
        &two,
        Tid::from_parts(known.timestamp_micros() + 5, 0).unwrap(),
    );
    // She leaves while his server is looked up, which is before anything is
    // signed in her name.
    let (path, ann) = (two.home.server.path.clone(), two.ann.did.clone());
    let document = two.ben.document().to_string();
    two.world.does(&two.ben.at(), move |_| {
        let store = solarpds_store::Store::open(&path).unwrap();
        store.deactivate(&ann, now() * 1_000_000).unwrap();
        says(200, &document)
    });
    again(&mut two);
    let asked = two.world.asked();
    assert!(asked.iter().any(|asked| asked.at == two.ben.at()));
    assert!(asked.iter().all(|asked| !asked.at.starts_with(LATEST)));
    again(&mut two);
    assert_eq!(two.world.asked().len(), 0);
}

#[test]
fn an_answer_that_an_app_has_to_be_asked_about_is_asked_for_again_if_it_cannot_be() {
    let (world, mut home, ann, _, space) = managed();
    let ben = crate::space_support::Person::new("bea", "away.test");
    ben.publish(&world);
    let known = Tid::from_parts((now() - 1000) * 1_000_000, 0).unwrap();
    let of = hosted(&home, &space);
    home.server
        .store()
        .space_wrote(
            &of,
            of.policy(),
            Did::new(&ben.did).unwrap(),
            known,
            &[1; 32],
            now() * 1_000_000,
        )
        .unwrap();
    let newer = Tid::from_parts(known.timestamp_micros() + 5, 0).unwrap();
    let commit = json!({"commit": {
        "space": space,
        "repo": ben.did,
        "rev": newer.to_string(),
        "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk="},
    }});
    world.put(LATEST, commit.to_string());
    world.say(CHECK, 503, None, "");
    settle(&home);
    home.restart();
    until("the app is not asked", || world.count_asked(CHECK) == 1);
    settle(&home);
    let at = |rev: Tid| [(ben.did.clone(), rev.to_string())];
    assert_eq!(writers(&home, &space), at(known));
    // Within the hour it is not. After that it is with the next look.
    world.put(CHECK, json!({"read": true, "write": true}).to_string());
    after(&home, 1000);
    assert_eq!(writers(&home, &space), at(known));
    home.set_clock(now() + 3700);
    settle(&home);
    assert_eq!(writers(&home, &space), at(newer));
    assert_eq!(world.count_asked(LATEST), 2);
    // Where that is known already nobody else is asked about it.
    world.asked();
    home.restart();
    until("he is not asked", || world.count_asked(LATEST) == 1);
    settle(&home);
    rests(&home);
    assert_eq!(world.count_asked(CHECK), 0);
    assert_eq!(ann.host, "home.test");
}

#[test]
fn bytes_in_a_header_have_the_alphabet_and_the_padding_of_the_standard() {
    for (bytes, want) in [
        (&b""[..], ""),
        (b"\xfb", "+w=="),
        (b"\xfb\xff", "+/8="),
        (b"\xfb\xff\xfe", "+//+"),
    ] {
        assert_eq!(base64(bytes), want);
    }
}
