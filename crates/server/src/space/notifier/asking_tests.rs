//! What writers elsewhere are asked after a sleep, by what a server that has
//! their repo makes of it, and what comes of each answer.

use super::super::round::tests::{
    CHECK, LATEST, READER, Two, after, asked_at, hosted, is_at, managed, note, refuses, rests,
    says, settle, two, updates, writers,
};
use super::*;
use crate::oauth_support::{claims, now};
use crate::space_support::{Asked, Ill, by_members, send, until};
use serde_json::{Value as Json, json};
use solarpds_space::Member;
use solarpds_store::space::CameFrom;
use std::sync::{Arc, Mutex};

/// Starts Ann's server again, and waits until it has asked everybody.
fn again(two: &mut Two) {
    two.world.asked();
    two.home.restart();
    settle(&two.home);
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
    let said = std::mem::take(&mut *said.lock().unwrap());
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
    // Nothing came of it, for the server was not there. So he is asked again.
    let there = writers(&two.home, &two.space);
    assert_eq!(there, [(two.ben.did.clone(), known.to_string())]);
    after(&two.home, 60 * 60 * 1000);
    assert_eq!(asked_at(&two.world, LATEST).len(), 1);
}

/// Which answers are the last, and which are asked for again after a minute.
#[test]
fn whoever_has_not_answered_yet_is_asked_again_and_whoever_has_is_not() {
    let known = |two: &mut Two| two.hears_of(&two.ben.did, 1);
    let ahead = (now() + 3600) * 1_000_000;
    let commit = |two: &Two, micros: u64| {
        let rev = Tid::from_parts(micros, 0).unwrap();
        is_at(two, rev);
        rev
    };
    let answers = [
        (says(401, ""), 1),
        (refuses(401, "AuthenticationRequired"), 1),
        (refuses(500, "InternalServerError"), 1),
        (says(530, ""), 1),
        (says(200, "{}"), 0),
        (refuses(400, "RepoNotFound"), 0),
        (refuses(403, "NotAuthorized"), 0),
        (says(404, ""), 0),
        (says(501, ""), 0),
        (says(302, ""), 0),
    ];
    for (answer, more) in answers {
        let mut two = two();
        known(&mut two);
        let said = answer.clone();
        two.world.does(LATEST, move |_| said.clone());
        again(&mut two);
        assert_eq!(asked_at(&two.world, LATEST).len(), 1, "{answer:?}");
        assert_eq!(super::super::round::tests::is_running(&two.home), more == 1);
        after(&two.home, 60 * 1000);
        assert_eq!(asked_at(&two.world, LATEST).len(), more, "{answer:?}");
    }
    // One that is from hours ahead, by the clock here, until that is right.
    let mut two = two();
    let before = known(&mut two);
    let rev = commit(&two, ahead);
    again(&mut two);
    let at = |two: &Two, rev: Tid| {
        let want = [(two.ben.did.clone(), rev.to_string())];
        assert_eq!(writers(&two.home, &two.space), want);
    };
    at(&two, before);
    two.home.set_clock(now() + 3600);
    after(&two.home, 60 * 1000);
    at(&two, rev);
    rests(&two.home);
}

/// The box is there before the router, and has just found that nobody can be
/// looked up. Whoever writes in the next moment is heard all the same.
#[test]
fn whoever_could_not_be_looked_up_to_be_asked_is_not_kept_out_for_it() {
    let mut two = two();
    two.hears_of(&two.ben.did, 1);
    let list = two.ann.space("list");
    let may = [(&two.bea, true, true)];
    let policy = by_members(false, false);
    two.home.server.keep_space(&two.ann, &list, &policy, &may);
    settle(&two.home);
    two.world.make("plc.directory", Ill::Down);
    again(&mut two);
    let asked = two.world.asked();
    // One is known to write, and one is on a list.
    for (who, space) in [(&two.ben, &two.space), (&two.bea, &list)] {
        assert!(asked.iter().any(|one| one.at.contains(&who.did)));
        two.world.heal("plc.directory");
        let path = "com.example.note/one";
        let rev = two.away.server.write(who, space, path, &note("back"));
        settle(&two.away);
        rests(&two.away);
        assert_eq!(writers(&two.home, space), [(who.did.clone(), rev)]);
    }
}

/// It is not asked for ever about one who does not come back, and a server with
/// nobody to ask about has no time for it, however often it naps.
#[test]
fn whoever_never_comes_back_is_given_up_on_and_leaves_nothing_behind() {
    let mut two = two();
    two.hears_of(&two.ben.did, 1);
    settle(&two.home);
    two.world.make("away.test", Ill::Down);
    again(&mut two);
    let mut asked = 0;
    for _ in 0..25 * 12 {
        asked += two.world.count_asked("https://away.test/");
        two.world.asked();
        after(&two.home, 5 * 60 * 1000);
    }
    assert!((26..=31).contains(&asked), "{asked}");
    rests(&two.home);
    assert!(two.home.notifier().state().desk.next_ms().is_none());
    // Nobody elsewhere has written on Ben's.
    let store = two.away.server.store();
    for _ in 0..2 {
        for state in [
            solarpds_store::PowerState::Asleep,
            solarpds_store::PowerState::Awake,
        ] {
            store.set_power(state, None, now() * 1_000_000).unwrap();
            settle(&two.away);
            rests(&two.away);
        }
    }
    assert!(two.away.notifier().state().desk.next_ms().is_none());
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

/// A list has two hundred on it who have never written. They are on one server
/// here, which says so of each.
#[test]
fn of_many_who_never_wrote_only_some_are_asked_each_time() {
    let mut two = two();
    let list = two.ann.space("list");
    let people: Vec<_> = (0..200)
        .map(|n| crate::space_support::Person::new(&format!("m{n}"), "many.test"))
        .collect();
    let mut members = vec![(&two.ben, true, true)];
    for person in &people {
        person.publish(&two.world);
        members.push((person, true, true));
    }
    two.home
        .server
        .keep_space(&two.ann, &list, &by_members(false, false), &members);
    settle(&two.home);
    let latest = "https://many.test/xrpc/com.atproto.space.getLatestCommit";
    two.world.does(latest, |_| refuses(400, "RepoNotFound"));
    two.world.does(LATEST, |_| refuses(400, "RepoNotFound"));
    let mut all = std::collections::BTreeSet::new();
    for _ in 0..12 {
        again(&mut two);
        rests(&two.home);
        let asked = two.world.asked();
        let of = |asked: &&Asked| asked.at.contains("getLatestCommit");
        let asked: Vec<String> = asked.iter().filter(of).map(|a| a.at.clone()).collect();
        assert_eq!(asked.len(), 64);
        all.extend(asked);
    }
    assert!(all.len() > 128, "others the next time: {}", all.len());
    assert_eq!(writers(&two.home, &list), []);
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
    // It is after a minute.
    world.put(CHECK, json!({"read": true, "write": true}).to_string());
    after(&home, 1000);
    assert_eq!(writers(&home, &space), at(known));
    after(&home, 60 * 1000);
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

/// Ann's account goes away and comes back.
fn is_away_for_a_while(two: &Two) {
    let store = two.home.server.store();
    store.deactivate(&two.ann.did, now() * 1_000_000).unwrap();
    store.activate(&two.ann.did, now() * 1_000_000).unwrap();
    // The server hears of it by itself. This is so that it surely has by now.
    two.home.notifier().has_come();
    two.home.notifier().heard(&store);
    settle(&two.home);
}

/// Somebody elsewhere wrote while Ann's account was away, and was told that it is
/// not there. When it is active again they are asked, within the hour in which the
/// server had started and asked everybody. That is so once an hour.
#[test]
fn those_elsewhere_are_asked_when_an_account_becomes_active() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 1);
    again(&mut two);
    assert_eq!(two.world.count_asked(LATEST), 1);
    let newer = Tid::from_parts(known.timestamp_micros() + 5, 0).unwrap();
    is_at(&two, newer);
    is_away_for_a_while(&two);
    assert_eq!(two.world.count_asked(LATEST), 2);
    let at = |rev: Tid| [(two.ben.did.clone(), rev.to_string())];
    assert_eq!(writers(&two.home, &two.space), at(newer));
    for _ in 0..5 {
        is_away_for_a_while(&two);
    }
    assert_eq!(two.world.count_asked(LATEST), 2);
    // Nor are the others forgotten.
    two.home.set_clock(now() + 3601);
    after(&two.home, 3601 * 1000);
    rests(&two.home);
    assert_eq!(two.world.count_asked(LATEST), 3);
}

/// A space has come here in a move, with Ben on its list and not among its
/// writers. If he wrote before it was copied he had been taken out where it was.
#[test]
fn who_was_taken_out_where_a_space_was_is_not_let_in_by_being_asked() {
    for (is_after, is_in) in [(false, false), (true, true)] {
        let two = two();
        let at = now() * 1_000_000;
        let space = SpaceRef::new(&two.space).unwrap();
        let hosted = hosted(&two.home, &two.space);
        let store = two.home.server.store();
        let may = Member {
            read: true,
            write: true,
        };
        let ben = Did::new(&two.ben.did).unwrap();
        store.space_members_put(&hosted, &[(ben, may)], at).unwrap();
        let mut copy = Vec::new();
        store.space_meta_export(&hosted, &mut copy).unwrap();
        store.deactivate(&two.ann.did, at).unwrap();
        let ann = store.account(&two.ann.did).unwrap().unwrap();
        let since = store.space_copy_since(space, at).unwrap();
        store
            .space_meta_import_from(
                &ann,
                space,
                &mut &copy[..],
                CameFrom {
                    server: "https://old.example.com",
                    repo_follows: false,
                    since: Some(since),
                    listed: None,
                },
                at,
            )
            .unwrap();
        // His server's clock may be behind by a few minutes, and not by more.
        let wrote = if is_after {
            at - 240_000_000
        } else {
            at - 360_000_000
        };
        is_at(&two, Tid::from_parts(wrote, 0).unwrap());
        assert_eq!(two.world.count_asked(LATEST), 0);
        store.activate(&two.ann.did, at).unwrap();
        until("he is not asked", || two.world.count_asked(LATEST) == 1);
        settle(&two.home);
        rests(&two.home);
        let names = writers(&two.home, &two.space);
        assert_eq!(
            names.iter().any(|(who, _)| *who == two.ben.did),
            is_in,
            "{names:?}"
        );
    }
}

/// Ben is on the list as one who may write. He wrote a second time while this
/// server heard nothing of it, and was taken out after that. He is asked when the server
/// starts again, and is not to be back by what he had written before he was taken out.
#[test]
fn who_was_taken_out_is_not_back_by_being_asked_for_what_he_wrote_before() {
    let mut two = two();
    let known = two.hears_of(&two.ben.did, 1);
    let ben_did = two.ben.did.clone();
    let ben = Did::new(&ben_did).unwrap();
    let may = Member {
        read: true,
        write: true,
    };
    let at = now() * 1_000_000 + 10_000_000;
    let store = two.home.server.store();
    let place = hosted(&two.home, &two.space);
    store.space_members_put(&place, &[(ben, may)], at).unwrap();
    // This was a second before he was taken out, and is not heard of here.
    is_at(&two, Tid::from_parts(at - 1_000_000, 0).unwrap());
    let place = hosted(&two.home, &two.space);
    let step = store.space_writer_remove(&place, ben, at).unwrap().unwrap();
    assert!(known.timestamp_micros() < at - 1_000_000);
    assert!(step.rev.timestamp_micros() >= at);
    assert_eq!(writers(&two.home, &two.space), []);
    drop(store);
    again(&mut two);
    rests(&two.home);
    assert_eq!(two.world.count_asked(LATEST), 1);
    assert_eq!(writers(&two.home, &two.space), []);
}

/// The same with what he wrote ten minutes before he was taken out, which is more than a
/// clock may be behind.
#[test]
fn who_was_taken_out_is_not_back_by_what_he_wrote_ten_minutes_before() {
    let mut two = two();
    two.hears_of(&two.ben.did, 1);
    let ben_did = two.ben.did.clone();
    let ben = Did::new(&ben_did).unwrap();
    let may = Member {
        read: true,
        write: true,
    };
    let at = now() * 1_000_000 + 20 * 60 * 1_000_000;
    two.home.set_clock(now() + 20 * 60);
    let store = two.home.server.store();
    let place = hosted(&two.home, &two.space);
    store.space_members_put(&place, &[(ben, may)], at).unwrap();
    is_at(&two, Tid::from_parts(at - 10 * 60 * 1_000_000, 0).unwrap());
    let place = hosted(&two.home, &two.space);
    store.space_writer_remove(&place, ben, at).unwrap().unwrap();
    drop(store);
    again(&mut two);
    rests(&two.home);
    assert_eq!(two.world.count_asked(LATEST), 1);
    assert_eq!(writers(&two.home, &two.space), []);
}
