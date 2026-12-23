//! Second review, of the mends up to 8df2cce. The apps that manage spaces are
//! asked in turns of their own, `FOR_APPS`: four at once, three for one app,
//! two for strangers, and six may wait for one app. They are held apart by the
//! app alone. Who asks, and from which network, is looked at only for how
//! often strangers may, and for whoever is known in the space not at all.
//!
//! What comes of that is held here, each time with a control.
//!
//! - Whoever is known can hold all three turns of an app and all six places to
//!   wait in, by himself, with one token that is refused each time and so is
//!   never used up. Known is also whom the app let write once and has put out
//!   since, for as long as nobody takes them out of the writers as well, and
//!   whoever has an account here, whether they have to do with the space or
//!   not.
//! - One stranger, who need not even have a DID, holds both turns of strangers
//!   while one app is slow. Then nobody is asked about at any other app who
//!   has not written there yet, which is everybody who only reads.
//! - Strangers at an app leave those who are known there one turn and two
//!   places to wait in, and not three and six.
//! - Of the turns to ask anybody else one is kept for whoever is known, but
//!   strangers may take both places to wait in.
//!
//! Tried against a real server over real connections. What the others are
//! asked takes a fixed time, and nothing here goes by how fast this machine
//! is but that a request is taken in much less than that.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::{Value, json};
use solarpds_repo::token::base64url;
use solarpds_server::Told;
use solarpds_syntax::Tid;
use space_support::oauth::{Reply, now, unique};
use space_support::syncer::Syncer;
use space_support::{Ill, Person, Server, World, alg, by_members, start, until};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where an app is asked, after its name.
const CHECK: &str = "xrpc/com.atproto.managedspace.checkAccess";
/// Where an address is asked whether it wants to be told.
const CONFIRM: &str = "xrpc/com.atproto.space.confirmRegistration";

/// An app's yes or no.
fn may(is_so: bool) -> Told {
    Told {
        status: 200,
        retry_after: None,
        body: json!({"read": is_so, "write": is_so})
            .to_string()
            .into_bytes(),
    }
}

/// Publishes an app that manages spaces, at this name.
fn manager(world: &World, host: &str) {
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

/// A space of Ann's that this app manages.
fn managed(home: &Server, ann: &Person, name: &str, host: &str) -> String {
    let space = ann.space(name);
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": format!("did:web:{host}#access"),
    });
    home.keep_space(ann, &space, &policy, &[]);
    space
}

/// Ann's server, and people from elsewhere.
fn cast<const N: usize>(names: [&str; N]) -> (Arc<World>, Server, Person, [Person; N]) {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let people = names.map(|name| Person::new(name, "away.test"));
    for person in &people {
        person.publish(&world);
    }
    (world, home, ann, people)
}

/// A delegation token of `who` for a space.
fn sent(who: &Person, space: &str) -> String {
    let authority = space.split('/').nth(1).unwrap();
    let claims = json!({
        "iss": who.did,
        "sub": space,
        "aud": format!("{authority}#atproto_pds"),
        "iat": now() + 2,
        "exp": now() + 302,
        "jti": unique(),
    });
    let header =
        json!({"typ": "atproto-space-delegation+jwt", "alg": alg(&who.key), "kid": "#atproto"});
    let text = format!(
        "{}.{}",
        base64url(header.to_string().as_bytes()),
        base64url(claims.to_string().as_bytes())
    );
    format!("{text}.{}", base64url(&who.key.sign(text.as_bytes())))
}

/// Asks for a credential from a network, with this besides the space.
fn authorize(home: &Server, from: &str, space: &str, more: Value) -> Reply {
    let mut input = json!({"space": space, "credentialKey": Syncer::new(7).credential_key()});
    space_support::put_over(&mut input, more);
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {from}\r\n");
    let method = "com.atproto.space.authorizeSpaceSync";
    home.ask("POST", method, &headers, &input.to_string())
}

/// Sends word from a network that a repo of `who` in a space has changed.
fn tell(home: &Server, from: &str, who: &Person, space: &str) -> Reply {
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
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {from}\r\n{token}");
    home.ask("POST", METHOD, &headers, &body.to_string())
}

/// Says that it is over when it is let go of, also by a test that fails: who
/// goes on until then would go on for ever.
struct Over<'a>(&'a AtomicBool);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// How many connections one person asks from, again and again.
const HANDS: usize = 14;

/// Ben, who writes in a space that an app manages, asks for a credential
/// every quarter of a second, while `other` asks for one from `HANDS`
/// connections with one and the same token, which the app refuses each time.
/// Gives how many of Ben's twelve were refused, and how often the app was
/// asked about the other.
fn beside(
    world: &World,
    home: &Server,
    space: &str,
    ben: &Person,
    other: &Person,
) -> (usize, usize) {
    let token = sent(other, space);
    let over = AtomicBool::new(false);
    let of_other = format!("repo={}", other.did.replace(':', "%3A"));
    world.asked();
    let refused = std::thread::scope(|scope| {
        for _ in 0..HANDS {
            let (token, over) = (&token, &over);
            scope.spawn(move || {
                while !over.load(Ordering::SeqCst) {
                    let input = json!({"delegationToken": token});
                    let reply = authorize(home, "20.0.0.1", space, input);
                    assert_ne!(reply.status, 200, "{}", reply.text());
                }
            });
        }
        let _over = Over(&over);
        std::thread::sleep(Duration::from_millis(500));
        let mut refused = 0;
        for _ in 0..12 {
            let input = json!({"delegationToken": sent(ben, space)});
            let reply = authorize(home, "203.0.113.9", space, input);
            if reply.status != 200 {
                assert_eq!(reply.status, 503, "{}", reply.text());
                assert_eq!(reply.header("retry-after"), Some("60"));
                refused += 1;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        refused
    });
    let asked = world.asked();
    let asked = asked.iter().filter(|asked| asked.at.contains(&of_other));
    (refused, asked.count())
}

/// The app of the space in the next three: it lets in whoever is on its list,
/// and takes a fifth of a second to say so.
fn doorkeeper(world: &World, list: &Arc<Mutex<Vec<String>>>) {
    manager(world, "manager.test");
    let list = list.clone();
    world.does(&format!("https://manager.test/{CHECK}"), move |asked| {
        std::thread::sleep(Duration::from_millis(200));
        let list = list.lock().unwrap();
        may(list
            .iter()
            .any(|did| asked.at.contains(&did.replace(':', "%3A"))))
    });
}

#[test]
fn a_writer_is_let_in_whatever_somebody_does_whom_the_app_has_put_out() {
    let (world, home, ann, [ben, eve]) = cast(["ben", "eve"]);
    let list = Arc::new(Mutex::new(vec![ben.did.clone(), eve.did.clone()]));
    doorkeeper(&world, &list);
    let space = managed(&home, &ann, "managed", "manager.test");
    // Both have written there. Then the app puts Eve out.
    for who in [&ben, &eve] {
        assert_eq!(tell(&home, "203.0.113.9", who, &space).status, 200);
    }
    list.lock().unwrap().pop();
    let (refused, asked) = beside(&world, &home, &space, &ben, &eve);
    assert_eq!(
        refused, 0,
        "of 12 that Ben asked for so many were refused, while the app was asked {asked} times \
         about Eve alone"
    );
}

#[test]
fn a_writer_is_let_in_whatever_somebody_does_who_only_has_an_account_here() {
    let world = World::new();
    let [ann, eve] = ["ann", "eve"].map(|name| Person::new(name, "home.test"));
    let home = start(&world, "home.test", &[&ann, &eve]);
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let list = Arc::new(Mutex::new(vec![ben.did.clone()]));
    doorkeeper(&world, &list);
    let space = managed(&home, &ann, "managed", "manager.test");
    assert_eq!(tell(&home, "203.0.113.9", &ben, &space).status, 200);
    let (refused, asked) = beside(&world, &home, &space, &ben, &eve);
    assert_eq!(
        refused, 0,
        "of 12 that Ben asked for so many were refused, while the app was asked {asked} times \
         about Eve alone"
    );
}

/// Eve has an account here and Dan another, who keeps two spaces whose apps
/// take six seconds to say anything. She asks about both from as many
/// connections as she likes, and so do two strangers. Ben is let in all the
/// same where he writes, by an app that is well: neither one who is known nor
/// all strangers together have the last place to be asked in, or to wait in.
#[test]
fn a_writer_is_let_in_while_somebody_who_lives_here_has_two_slow_apps_asked() {
    let world = World::new();
    let [ann, eve, dan] = ["ann", "eve", "dan"].map(|name| Person::new(name, "home.test"));
    let home = start(&world, "home.test", &[&ann, &eve, &dan]);
    let ben = Person::new("ben", "away.test");
    ben.publish(&world);
    let kept = |of: &Person, name: &str| {
        let host = format!("{name}.test");
        manager(&world, &host);
        world.does(&format!("https://{host}/{CHECK}"), |_| may(true));
        managed(&home, of, name, &host)
    };
    let space = kept(&ann, "well");
    assert_eq!(tell(&home, "203.0.113.9", &ben, &space).status, 200);
    let slow = ["slow", "slower"].map(|name| {
        let space = kept(&dan, name);
        // What the app is called is looked up while it is well.
        assert_eq!(authorize(&home, "20.0.9.1", &space, json!({})).status, 200);
        world.make(&format!("{name}.test"), Ill::Slow(Duration::from_secs(6)));
        space
    });
    let tokens = slow.each_ref().map(|space| sent(&eve, space));
    let over = AtomicBool::new(false);
    world.asked();
    let answers = std::thread::scope(|scope| {
        for hand in 0..32 {
            let (home, over, space) = (&home, &over, &slow[hand % 2]);
            // Half of them ask for her, and half in nobody's name.
            let (from, input) = match hand / 2 % 4 {
                0 | 1 => ("20.0.0.1", json!({"delegationToken": tokens[hand % 2]})),
                2 => ("20.0.1.1", json!({})),
                _ => ("20.0.2.1", json!({})),
            };
            scope.spawn(move || {
                while !over.load(Ordering::SeqCst) {
                    if authorize(home, from, space, input.clone()).status != 200 {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            });
        }
        let _over = Over(&over);
        until("the slow apps are not asked", || {
            world.count_asked("https://slow") >= 4
        });
        std::thread::sleep(Duration::from_millis(500));
        (0..12)
            .map(|_| {
                let input = json!({"delegationToken": sent(&ben, &space)});
                let reply = authorize(&home, "203.0.113.9", &space, input);
                std::thread::sleep(Duration::from_millis(250));
                reply.status
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(answers, [200; 12]);
}

/// The control: a stranger who does the same is in nobody's way.
#[test]
fn a_writer_is_let_in_whatever_a_stranger_does_with_one_token() {
    let (world, home, ann, [ben, eve]) = cast(["ben", "eve"]);
    let list = Arc::new(Mutex::new(vec![ben.did.clone()]));
    doorkeeper(&world, &list);
    let space = managed(&home, &ann, "managed", "manager.test");
    assert_eq!(tell(&home, "203.0.113.9", &ben, &space).status, 200);
    let (refused, _) = beside(&world, &home, &space, &ben, &eve);
    assert_eq!(refused, 0);
}

/// One app is slow, and one stranger asks about its space, from one network
/// and in nobody's name. `newcomer` is somebody the other app lets in, who has
/// not written there.
fn beside_a_slow_app(has_written: bool) -> (Reply, Duration) {
    let (world, home, ann, [fay]) = cast(["fay"]);
    let [idle, well] = ["idle", "well"].map(|name| {
        let host = format!("{name}.test");
        manager(&world, &host);
        world.does(&format!("https://{host}/{CHECK}"), |_| may(true));
        managed(&home, &ann, name, &host)
    });
    if has_written {
        assert_eq!(tell(&home, "203.0.113.9", &fay, &well).status, 200);
    }
    // What the app is called is looked up while it is well.
    assert_eq!(authorize(&home, "20.0.0.1", &idle, json!({})).status, 200);
    world.make("idle.test", Ill::Slow(Duration::from_secs(9)));
    world.asked();
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let (home, idle) = (&home, &idle);
            scope.spawn(move || authorize(home, "20.0.0.1", idle, json!({})));
        }
        until("the slow app is not asked", || {
            world.count_asked(&format!("https://idle.test/{CHECK}")) > 0
        });
        std::thread::sleep(Duration::from_millis(700));
        let began = Instant::now();
        let input = json!({"delegationToken": sent(&fay, &well)});
        let reply = authorize(&home, "203.0.113.9", &well, input);
        (reply, began.elapsed())
    })
}

#[test]
fn a_slow_app_and_one_stranger_leave_a_turn_to_who_reads_a_space_of_the_next_app() {
    let (reply, took) = beside_a_slow_app(false);
    assert_eq!(
        reply.status,
        200,
        "after {} ms, retry-after {:?}: {}",
        took.as_millis(),
        reply.header("retry-after"),
        reply.text()
    );
}

/// The control: whoever has written there is let in at once.
#[test]
fn a_slow_app_and_one_stranger_leave_a_turn_to_who_writes_in_a_space_of_the_next_app() {
    let (reply, took) = beside_a_slow_app(true);
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(took < Duration::from_secs(3), "{took:?}");
}

/// Five people of one server write at the same moment in a space whose app
/// takes a second and a half, with or without strangers who ask about it.
/// Gives how each of them was answered.
fn five_at_once(strangers: usize) -> Vec<u16> {
    let (world, home, ann, five) = cast(["one", "two", "three", "four", "five"]);
    manager(&world, "manager.test");
    let ask = format!("https://manager.test/{CHECK}");
    world.does(&ask, |_| may(true));
    let space = managed(&home, &ann, "managed", "manager.test");
    for who in &five {
        assert_eq!(tell(&home, "203.0.113.9", who, &space).status, 200);
    }
    world.make("manager.test", Ill::Slow(Duration::from_millis(1500)));
    world.asked();
    std::thread::scope(|scope| {
        for _ in 0..strangers {
            let (home, space) = (&home, &space);
            scope.spawn(move || authorize(home, "20.0.0.1", space, json!({})));
        }
        if strangers > 0 {
            until("the app is not asked", || world.count_asked(&ask) == 2);
            std::thread::sleep(Duration::from_millis(300));
        }
        let all: Vec<_> = five
            .iter()
            .map(|who| {
                let (home, space) = (&home, &space);
                scope.spawn(move || tell(home, "203.0.113.9", who, space).status)
            })
            .collect();
        all.into_iter().map(|one| one.join().unwrap()).collect()
    })
}

#[test]
fn five_who_write_at_once_are_heard_while_strangers_ask_about_the_same_space() {
    assert_eq!(five_at_once(6), [200; 5]);
}

/// The control.
#[test]
fn five_who_write_at_once_are_heard_while_nobody_else_asks() {
    assert_eq!(five_at_once(0), [200; 5]);
}

/// Two members ask at the same moment to be told of a space at an address of
/// their own, which takes a second and a half to say yes. Strangers with slow
/// servers have every turn that is theirs, and `waiting` more of them wait.
/// Gives how the members were answered.
fn two_members(waiting: usize) -> Vec<(u16, String)> {
    let (world, home, ann, two) = cast(["ben", "bea"]);
    let space = ann.space("room");
    let members = [(&two[0], true, true), (&two[1], true, true)];
    home.keep_space(&ann, &space, &by_members(false, false), &members);
    for n in 0..2 {
        let at = format!("https://reader{n}.test/{CONFIRM}");
        world.does(&at, |asked| {
            std::thread::sleep(Duration::from_millis(1500));
            Told {
                status: 200,
                retry_after: None,
                body: json!({"challenge": asked.json["challenge"]})
                    .to_string()
                    .into_bytes(),
            }
        });
    }
    let slow: Vec<Person> = (0..4 + waiting)
        .map(|n| {
            let host = format!("slow{n}.test");
            let mut cat = Person::new(&format!("cat{n}"), &host);
            cat.did = format!("did:web:{host}");
            let at = format!("https://{host}/.well-known/did.json");
            world.put(&at, cat.document().to_string());
            world.make(&host, Ill::Slow(Duration::from_secs(8)));
            cat
        })
        .collect();
    std::thread::scope(|scope| {
        for (n, cat) in slow.iter().enumerate() {
            let (home, space) = (&home, &space);
            scope.spawn(move || {
                let input = json!({"delegationToken": sent(cat, space)});
                authorize(home, &format!("20.0.{n}.1"), space, input)
            });
        }
        until("the turns are not taken", || {
            world.count_asked("https://slow") == 4
        });
        std::thread::sleep(Duration::from_millis(500));
        let all: Vec<_> = two
            .iter()
            .enumerate()
            .map(|(n, who)| {
                let (home, space) = (&home, &space);
                scope.spawn(move || {
                    let input = json!({
                        "delegationToken": sent(who, space),
                        "notify": {"endpoint": format!("https://reader{n}.test"), "token": "s"},
                    });
                    let reply = authorize(home, &format!("203.0.{n}.9"), space, input);
                    let wait = reply.header("retry-after").unwrap_or("none").to_owned();
                    (reply.status, wait)
                })
            })
            .collect();
        all.into_iter().map(|one| one.join().unwrap()).collect()
    })
}

#[test]
fn two_members_at_once_are_let_in_while_strangers_have_the_turns_and_wait_for_more() {
    let let_in = (200, "none".to_owned());
    assert_eq!(two_members(2), [let_in.clone(), let_in]);
}

/// The control: with nobody else waiting the second waits for the first.
#[test]
fn two_members_at_once_are_let_in_while_strangers_have_only_the_turns() {
    let let_in = (200, "none".to_owned());
    assert_eq!(two_members(0), [let_in.clone(), let_in]);
}

/// Whatever becomes of who has a turn at an app, it is given back: strangers
/// who are answered nothing, people who are known and are answered nonsense,
/// and requests nobody waits for any more. This holds.
#[test]
fn every_turn_at_an_app_is_given_back() {
    let (world, home, ann, five) = cast(["one", "two", "three", "four", "five"]);
    manager(&world, "manager.test");
    let ask = format!("https://manager.test/{CHECK}");
    world.does(&ask, |_| may(true));
    let space = managed(&home, &ann, "managed", "manager.test");
    for who in &five {
        assert_eq!(tell(&home, "203.0.113.9", who, &space).status, 200);
    }
    for ill in [
        Ill::Slow(Duration::from_millis(12_000)),
        Ill::Down,
        Ill::Says(200, None),
        Ill::Says(500, None),
    ] {
        world.make("manager.test", ill);
        std::thread::scope(|scope| {
            for who in &five {
                let (home, space) = (&home, &space);
                scope.spawn(move || {
                    assert_ne!(tell(home, "203.0.113.9", who, space).status, 200);
                });
                scope.spawn(move || {
                    let reply = authorize(home, "20.0.0.1", space, json!({}));
                    assert_ne!(reply.status, 200);
                });
            }
        });
    }
    world.heal("manager.test");
    // Then as many are there at once as may be: three for one app.
    let [there, most] = [(); 2].map(|()| Arc::new(AtomicUsize::new(0)));
    let (now_there, at_most) = (there, most.clone());
    world.does(&ask, move |_| {
        let now = now_there.fetch_add(1, Ordering::SeqCst) + 1;
        at_most.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1000));
        now_there.fetch_sub(1, Ordering::SeqCst);
        may(true)
    });
    std::thread::scope(|scope| {
        for who in &five {
            let (home, space) = (&home, &space);
            scope.spawn(move || {
                assert_eq!(tell(home, "203.0.113.9", who, space).status, 200);
            });
        }
    });
    assert_eq!(most.load(Ordering::SeqCst), 3);
}
