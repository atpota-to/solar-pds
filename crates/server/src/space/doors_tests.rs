//! What strangers can take from others, and what they can learn, asked over
//! real connections. Whoever sends rubbish, or sends a great deal, is not to
//! take the place of what somebody needs who belongs in a space, and nobody is
//! to learn from an answer who is known here.

use super::caller::tests::{Here, start};
use super::memory::Unlisted;
use super::sync::tests::{app, attested, authorize_from, echo, managed, manager, says, sent};
use crate::oauth::{Told, hold};
use crate::oauth_support::{Reply, now};
use crate::space_support::syncer::{Mac, Syncer};
use crate::space_support::{Ill, Person, World, by_members, until};
use serde_json::json;
use solarpds_repo::Curve;
use solarpds_store::{PowerState, Store};
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::sync::Arc;
use std::time::Duration;

/// The header line that says which network a request is from.
fn network(n: usize) -> String {
    format!("X-Forwarded-For: 20.{}.{}.1\r\n", n / 256, n % 256)
}

/// The revision a repo would have at this moment.
fn rev() -> String {
    Tid::from_parts(now() * 1_000_000, 1).unwrap().to_string()
}

/// What an answer says, with everything a stranger can see of it but the time. That
/// goes on between one answer and the next, by some seconds where the machine is slow,
/// so what is a few seconds short of an hour counts as one.
fn whole(reply: &Reply) -> (u16, Option<String>, String) {
    let after = reply.header("retry-after").map(|secs| {
        let hour = matches!(secs.parse(), Ok(3580..=3600));
        if hour { "3600" } else { secs }.to_owned()
    });
    (reply.status, after, reply.text())
}

/// Sends word from a network that a repo of `who` in `space` has changed.
fn tell(here: &Here, from: usize, who: &Person, space: &str) -> Reply {
    const METHOD: &str = "com.atproto.space.notifyRepoUpdate";
    let authority = space.split('/').nth(1).unwrap();
    let token = who.service_token(authority, METHOD, json!({}));
    let body = json!({
        "space": space,
        "repo": who.did,
        "repoRev": rev(),
        "data": {"$bytes": crate::space_support::syncer::base64(&[7; 32]).trim_end_matches('=')},
    });
    let headers = format!("Content-Type: application/json\r\n{}{token}", network(from));
    here.server.ask("POST", METHOD, &headers, &body.to_string())
}

/// Shows a credential for a space of `authority` that is signed with its key,
/// to read what `author` has in it.
fn show(here: &Here, from: usize, authority: &Person, author: &Person) -> Reply {
    let space = authority.space("room");
    let mut syncer = Syncer::new(1);
    syncer.forge(authority, &space, json!({}));
    let headers = format!(
        "{}{}{}",
        network(from),
        syncer.headers(&author.did),
        syncer.accept(Mac::Commit)
    );
    let target = format!(
        "com.atproto.space.getLatestCommit?space={space}&repo={}",
        author.did
    );
    here.server.ask("GET", &target, &headers, "")
}

/// Ann, whose server it is, and somebody whom it has looked up and somebody
/// whom it has not, both from elsewhere.
fn known_and_not(world: &Arc<World>) -> (Here, Person, [Person; 2]) {
    let ann = Person::new("ann", "home.test");
    let here = start(world, "home.test", &[&ann]);
    let away = ["ben", "cat"].map(|name| Person::new(name, "away.test"));
    for person in &away {
        person.publish(world);
    }
    (here, ann, away)
}

/// The three ways there are to have this server look at whether somebody
/// signed something, each in the name of `who` and for nothing that is here.
const WAYS: [fn(&Here, &Person, &Person) -> Reply; 3] = [
    |here, ann, who| {
        let space = ann.space("never");
        let token = sent(who, &space, json!({}));
        authorize_from(here, 1, &space, json!({"delegationToken": token}))
    },
    |here, ann, who| tell(here, 1, who, &ann.space("never")),
    |here, ann, who| show(here, 1, who, ann),
];

/// Three forged signatures one after another get the same three answers, and
/// have as many documents read, whether the person is known here or not.
#[test]
fn forged_signatures_are_answered_alike_for_whoever_is_known_here_and_whoever_is_not() {
    for (way, ask) in WAYS.iter().enumerate() {
        for ill in [None, Some(Ill::Down), Some(Ill::Says(404, None))] {
            let world = World::new();
            let (here, ann, [ben, cat]) = known_and_not(&world);
            // Ben was here a moment ago, by the same way or another.
            let true_one = show(&here, 2, &ben, &ann);
            assert_eq!(true_one.error(), (400, "RepoNotFound".into()));
            assert_eq!(world.asked().len(), 1);
            if let Some(ill) = ill {
                world.make("plc.directory", ill);
            }
            let thrice = |who: &Person| {
                let forger = who.with_key(Curve::K256, 9);
                [(); 3].map(|()| {
                    std::thread::sleep(Duration::from_millis(5));
                    let answer = whole(&ask(&here, &ann, &forger));
                    let said = answer.2.replace(&who.did, "whom");
                    (answer.0, answer.1, said, world.asked().len())
                })
            };
            let (of_ben, of_cat) = (thrice(&ben), thrice(&cat));
            assert_eq!(of_ben, of_cat, "{way} {ill:?}");
            assert_eq!(of_ben.each_ref().map(|answer| answer.3), [1, 0, 0]);
            if ill.is_none() {
                let refused = if way == 0 { 400 } else { 401 };
                assert_eq!(of_ben.each_ref().map(|a| a.0), [refused, 503, 503]);
            }
        }
    }
}

/// Has the server believe that so many notices came of writes in `space`,
/// each from an issuer and from a network of its own unless one is given.
fn heard(
    here: &Here,
    times: usize,
    space: &str,
    writes: bool,
    only: (Option<&str>, Option<usize>),
) {
    let mut counts = hold(&here.memory.spaces.writes);
    for n in 0..times {
        let issuer = only.0.map_or_else(|| format!("did:plc:{n}"), str::to_owned);
        let at = only.1.unwrap_or(1000 + n);
        let sent = Unlisted {
            issuer: &issuer,
            space,
            writes,
            from: Some(format!("20.{}.{}.0", at / 256, at % 256).parse().unwrap()),
        };
        let wait = counts.count_unlisted(&sent, here.memory.now_ms());
        assert_eq!(wait, None, "{n}");
    }
}

/// Whichever of the counts is full that a stranger's notice goes into, the
/// answer is the same about a space that is here and about one that is not.
/// So it is for somebody whom the list keeps out, who does not learn by it
/// that they are on one.
#[test]
fn a_stranger_who_is_told_to_wait_does_not_learn_which_spaces_are_here() {
    let world = World::new();
    let (here, ann, [ben, cat]) = known_and_not(&world);
    let (kept, never) = (ann.space("kept"), ann.space("never"));
    here.server.keep_space(
        &ann,
        &kept,
        &by_members(true, false),
        &[(&cat, false, false)],
    );
    for who in [&ben, &cat] {
        let both = |from| [&kept, &never].map(|space| whole(&tell(&here, from, who, space)));
        let [of_kept, of_never] = both(1);
        assert_eq!(of_kept, of_never);
        assert_eq!(of_kept.0, 400, "{}", of_kept.2);
        // The issuer's own, with the two there were.
        heard(&here, 58, "elsewhere", false, (Some(&who.did), None));
        let [of_kept, of_never] = both(2);
        assert_eq!(of_kept, of_never);
        assert_eq!((of_kept.0, of_kept.1.as_deref()), (429, Some("3600")));
        here.memory.skip_ms(3_600_000);
        // The network's, which is another for each space.
        heard(&here, 300, "elsewhere", false, (None, Some(3)));
        assert_eq!(both(3).map(|answer| answer.0), [400, 400]);
        here.memory.skip_ms(3_600_000);
        for space in [&kept, &never] {
            heard(&here, 300, space, false, (None, Some(3)));
        }
        let [of_kept, of_never] = both(3);
        assert_eq!(of_kept, of_never);
        assert_eq!((of_kept.0, of_kept.1.as_deref()), (429, Some("3600")));
        assert_eq!(both(4).map(|answer| answer.0), [400, 400]);
        here.memory.skip_ms(3_600_000);
        // And the space's.
        for space in [&kept, &never] {
            heard(&here, 600, space, false, (None, None));
        }
        let [of_kept, of_never] = both(5);
        assert_eq!(of_kept, of_never);
        assert_eq!((of_kept.0, of_kept.1.as_deref()), (429, Some("3600")));
        here.memory.skip_ms(3_600_000);
    }
}

/// Whoever writes in a space that is open to all is heard when strangers have
/// taken all of its room, until they are taken out of it.
#[test]
fn a_writer_is_heard_over_a_crowd_of_strangers_for_as_long_as_they_are_one() {
    let world = World::new();
    let (here, ann, [ben, cat]) = known_and_not(&world);
    let open = ann.space("open");
    here.server
        .keep_space(&ann, &open, &by_members(true, true), &[]);
    let told = |who: &Person| tell(&here, 1, who, &open).status;
    assert_eq!(told(&ben), 200);
    heard(&here, 599, &open, false, (None, None));
    assert_eq!((told(&ben), told(&cat)), (200, 429));
    let store = here.server.store();
    let hosted = store.hosted_space(SpaceRef::new(&open).unwrap());
    let did = Did::new(&ben.did).unwrap();
    store
        .space_writer_remove(&hosted.unwrap().unwrap(), did, now() * 1_000_000)
        .unwrap();
    assert_eq!(told(&ben), 429);
}

/// A crowd of those who write in an open space may send a great deal, and
/// then hold up only whoever sends much. Those on its list are not held up.
#[test]
fn a_crowd_of_writers_holds_up_neither_the_members_nor_whoever_sends_little() {
    let world = World::new();
    let (here, ann, [ben, cat]) = known_and_not(&world);
    let member = Person::new("dan", "away.test");
    member.publish(&world);
    let open = ann.space("open");
    here.server.keep_space(
        &ann,
        &open,
        &by_members(true, true),
        &[(&member, true, true)],
    );
    let told = |who: &Person| tell(&here, 1, who, &open);
    for who in [&ben, &cat, &member] {
        assert_eq!(told(who).status, 200);
        let sent = if who.did == ben.did { 58 } else { 100 };
        for _ in 0..sent {
            hold(&here.memory.spaces.writes).count(&who.did, None, here.memory.now_ms());
        }
    }
    heard(&here, 5999, &open, true, (None, None));
    for who in [&ben, &member] {
        let reply = told(who);
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    let reply = told(&cat);
    assert_eq!(reply.error(), (429, "RateLimitExceeded".into()));
    let after: u64 = reply.header("retry-after").unwrap().parse().unwrap();
    assert!((3500..=3600).contains(&after), "{after}");
    assert_eq!(told(&ben).status, 429, "it was his sixtieth");
}

/// Where the app is asked that manages a space.
const CHECK: &str = "xrpc/com.atproto.managedspace.checkAccess";

/// What an app says of someone who may read and write, or may not.
fn may(is_so: bool) -> Told {
    says(200, json!({"read": is_so, "write": is_so}))
}

/// Somebody on a server of their own, by whose name their DID goes, and which
/// takes its time.
fn slow(world: &World, name: &str) -> Person {
    let host = format!("{name}.test");
    let mut person = Person::new(name, &host);
    person.did = format!("did:web:{host}");
    let at = format!("https://{host}/.well-known/did.json");
    world.put(&at, person.document().to_string());
    world.make(&host, Ill::Slow(Duration::from_secs(12)));
    person
}

/// One who may not write there can have an app asked as often as their network
/// may, and then no more. Whoever writes there is asked about all the same,
/// from the same network too.
#[test]
fn whoever_an_app_refuses_does_not_use_up_what_those_it_lets_in_need() {
    let world = World::new();
    let (here, ann, [ben, cat]) = known_and_not(&world);
    let space = ann.space("managed");
    let policy = managed("did:web:manager.test#access");
    here.server.keep_space(&ann, &space, &policy, &[]);
    manager(&world, "manager.test");
    let friend = ben.did.replace(':', "%3A");
    world.does(&format!("https://manager.test/{CHECK}"), move |asked| {
        may(asked.at.contains(&friend))
    });
    assert_eq!(tell(&here, 1, &ben, &space).status, 200);
    let token = |who: &Person| json!({"delegationToken": sent(who, &space, json!({}))});
    // The first time he was a stranger too, so there are 299 left. They ask in
    // nobody's name.
    for n in 0..299 {
        let reply = authorize_from(&here, 1, &space, json!({}));
        assert_eq!(reply.status, 400, "{n}: {}", reply.text());
    }
    assert_eq!(authorize_from(&here, 1, &space, json!({})).status, 429);
    assert_eq!(tell(&here, 1, &cat, &space).status, 429);
    for _ in 0..3 {
        assert_eq!(tell(&here, 1, &ben, &space).status, 200);
        let reply = authorize_from(&here, 1, &space, token(&ben));
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
}

/// An app that is down, or slow, or nowhere, keeps no turn once it has been
/// given up on, and the next is asked.
#[test]
fn an_app_that_does_not_answer_keeps_no_turn_from_the_next() {
    let world = World::new();
    let (here, ann, [ben, cat]) = known_and_not(&world);
    let dan = Person::new("dan", "away.test");
    dan.publish(&world);
    let writers = [&ben, &cat, &dan];
    let keep = |name: &str| {
        let space = ann.space(name);
        let policy = managed(&format!("did:web:{name}.test#access"));
        here.server.keep_space(&ann, &space, &policy, &[]);
        if name != "nowhere" {
            manager(&world, &format!("{name}.test"));
            world.does(&format!("https://{name}.test/{CHECK}"), |_| may(true));
        }
        space
    };
    let [down, idle, nowhere, well] = ["down", "idle", "nowhere", "well"].map(keep);
    for space in [&down, &idle, &well] {
        for who in writers {
            assert_eq!(tell(&here, 1, who, space).status, 200);
        }
    }
    world.make("down.test", Ill::Down);
    for _ in 0..5 {
        for space in [&down, &nowhere] {
            let reply = tell(&here, 1, &ben, space);
            assert_eq!(reply.status, 503, "{}", reply.text());
        }
    }
    world.make("idle.test", Ill::Slow(Duration::from_secs(11)));
    std::thread::scope(|scope| {
        let (here, idle) = (&here, &idle);
        let waits = writers.map(|who| scope.spawn(move || tell(here, 1, who, idle).status));
        until("it is not asked", || {
            let at = format!("https://idle.test/{CHECK}");
            world.count_asked(&at) == 3 + 3
        });
        let began = std::time::Instant::now();
        assert_eq!(tell(here, 1, &ben, &well).status, 200);
        assert!(began.elapsed() < Duration::from_secs(2));
        for one in waits {
            assert_eq!(one.join().unwrap(), 503);
        }
    });
    world.heal("down.test");
    assert_eq!(tell(&here, 1, &ben, &down).status, 200);
}

/// Strangers whose servers never answer have every turn there is for them.
/// A member is let in meanwhile, by an app that is new to this server and to
/// an address that is to be told. And by whose name a token goes that somebody
/// else signed says nothing of whether they are a member.
#[test]
fn a_member_is_let_in_while_strangers_have_every_turn_they_can() {
    let world = World::new();
    let (here, ann, [ben, _]) = known_and_not(&world);
    let own = |name: &str| {
        let person = slow(&world, name);
        world.heal(&format!("{name}.test"));
        person
    };
    let (listed, not) = (own("listed"), own("not"));
    let space = ann.space("room");
    let members = [(&ben, true, true), (&listed, true, true)];
    here.server
        .keep_space(&ann, &space, &by_members(false, false), &members);
    let new = app(&world, "new.example.com", 5);
    world.does(
        "https://reader.test/xrpc/com.atproto.space.confirmRegistration",
        echo,
    );
    let crowd: Vec<Person> = (0..6).map(|n| slow(&world, &format!("slow{n}"))).collect();
    std::thread::scope(|scope| {
        for (n, who) in crowd.iter().enumerate() {
            let (here, space) = (&here, &space);
            scope.spawn(move || {
                let token = sent(who, space, json!({}));
                authorize_from(here, 20 + n, space, json!({"delegationToken": token}))
            });
        }
        until("the turns are not taken", || {
            let asked =
                |n: usize| world.count_asked(&format!("https://slow{n}.test/.well-known/did.json"));
            (0..6).map(asked).sum::<usize>() == 4
        });
        let began = std::time::Instant::now();
        let input = json!({
            "delegationToken": sent(&ben, &space, json!({})),
            "clientAttestation": attested(&new, &space, json!({})),
            "notify": {"endpoint": "https://reader.test", "token": "secret"},
        });
        let reply = authorize_from(&here, 1, &space, input);
        assert_eq!(reply.status, 200, "{}", reply.text());
        assert!(began.elapsed() < Duration::from_secs(5));
        let [of_listed, of_not] = [&listed, &not].map(|who| {
            let forger = who.with_key(Curve::K256, 9);
            let token = sent(&forger, &space, json!({}));
            whole(&authorize_from(
                &here,
                2,
                &space,
                json!({"delegationToken": token}),
            ))
        });
        assert_eq!(of_listed.0, 503, "{}", of_listed.2);
        assert_eq!(of_listed, of_not);
    });
}

/// A token that got its reader nothing is not used up. It is refused a second
/// time in the words of the first, whether there is such a space or not, and
/// is good once when its owner may read the space.
#[test]
fn a_token_that_was_refused_is_good_once_when_its_owner_may_read_the_space() {
    let world = World::new();
    let (here, ann, [ben, _]) = known_and_not(&world);
    let (kept, never) = (ann.space("kept"), ann.space("never"));
    let policy = by_members(false, false);
    here.server.keep_space(&ann, &kept, &policy, &[]);
    let tokens = [&kept, &never].map(|space| sent(&ben, space, json!({})));
    let show = |at: usize| {
        let input = json!({"delegationToken": tokens[at]});
        whole(&authorize_from(&here, 1, [&kept, &never][at], input))
    };
    let (of_kept, of_never) = ([show(0), show(0)], [show(1), show(1)]);
    assert_eq!(of_kept, of_never);
    assert_eq!(of_kept[0], of_kept[1]);
    assert_eq!(of_kept[0].0, 400, "{}", of_kept[0].2);
    let store = here.server.store();
    let hosted = store.hosted_space(SpaceRef::new(&kept).unwrap());
    let member = solarpds_space::Member {
        read: true,
        write: true,
    };
    let did = Did::new(&ben.did).unwrap();
    store
        .space_members_put(
            &hosted.unwrap().unwrap(),
            &[(did, member)],
            now() * 1_000_000,
        )
        .unwrap();
    assert_eq!(show(0).0, 200);
    let again = show(0);
    assert_eq!(again.0, 400);
    assert!(again.2.contains("good once"), "{}", again.2);
}

/// What goes wrong before a credential is given uses up no token: an app that
/// is silent, an address that does not confirm, a list that cannot be written.
#[test]
fn a_token_is_as_good_as_new_after_anything_that_went_wrong() {
    let world = World::new();
    let (here, ann, [ben, _]) = known_and_not(&world);
    let space = ann.space("managed");
    let policy = managed("did:web:manager.test#access");
    here.server.keep_space(&ann, &space, &policy, &[]);
    manager(&world, "manager.test");
    let ask = format!("https://manager.test/{CHECK}");
    world.does(&ask, |_| says(500, "{}"));
    let new = app(&world, "new.example.com", 5);
    let input = json!({
        "delegationToken": sent(&ben, &space, json!({})),
        "clientAttestation": attested(&new, &space, json!({})),
        "notify": {"endpoint": "https://reader.test", "token": "secret"},
    });
    let show = || authorize_from(&here, 1, &space, input.clone());
    assert_eq!(show().error(), (502, "UpstreamFailure".into()));
    world.does(&ask, |_| may(true));
    assert_eq!(show().error(), (400, "RegistrationNotConfirmed".into()));
    // Writes are closed as the address says yes, after all has been looked at.
    let confirm = "https://reader.test/xrpc/com.atproto.space.confirmRegistration";
    let path = here.server.path.clone();
    let power = move |state| {
        let store = Store::open(&path).unwrap();
        store.set_power(state, None, now() * 1_000_000).unwrap();
    };
    let closes = power.clone();
    world.does(confirm, move |asked| {
        closes(PowerState::WindingDown);
        echo(asked)
    });
    let closed = show();
    assert_eq!(closed.status, 503, "{}", closed.text());
    power(PowerState::Awake);
    world.does(confirm, echo);
    assert_eq!(show().status, 200);
    assert_eq!(show().error(), (400, "InvalidDelegationToken".into()));
}

/// Word of credentials taken back is no way to have a server write: where
/// nobody here has a repo in the space, nothing goes to the disk, and a store
/// that never had a space gets no tables for them.
#[test]
fn what_is_taken_back_for_a_space_that_nobody_here_writes_in_is_not_written_down() {
    const REVOKED: &str = "com.atproto.space.notifyCredentialsRevoked";
    let world = World::new();
    let (ben, eve) = (
        Person::new("ben", "home.test"),
        Person::new("eve", "x.test"),
    );
    eve.publish(&world);
    let home = start(&world, "home.test", &[&ben]);
    // As it starts it writes down what it serves as, and answers only after that.
    assert_eq!(home.server.ask("GET", "_health", "", "").status, 200);
    let db = rusqlite::Connection::open(&home.server.path).unwrap();
    let state = || -> (i64, i64) {
        let of = |sql: &str| db.query_row(sql, [], |row| row.get(0)).unwrap();
        (
            of("PRAGMA data_version"),
            of("SELECT count(*) FROM sqlite_master WHERE name LIKE 'space%'"),
        )
    };
    let before = state();
    let space = eve.space("empty");
    let token = eve.service_token(&ben.did, REVOKED, json!({}));
    let head = format!("Content-Type: application/json\r\n{token}");
    let body = json!({"space": space, "credentials": ["a", "b"]}).to_string();
    let reply = home.server.ask("POST", REVOKED, &head, &body);
    assert_eq!((reply.status, reply.text().as_str()), (200, ""));
    assert_eq!(state(), before);
    assert_eq!(before.1, 0);
    let now_ms = home.memory.now_ms();
    assert!(home.memory.spaces.is_revoked(&space, "a", now_ms));
}
