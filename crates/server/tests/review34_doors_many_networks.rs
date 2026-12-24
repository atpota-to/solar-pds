//! Fourth review, of the mend 1314376. What somebody known in a space has had
//! asked of other servers is counted for each network they ask from. So one who
//! asks from several has a share at each, and can keep their one turn busy for as
//! long as they go on.
//!
//! Two of the six turns are never strangers'. They are what lets a member in
//! while strangers with slow servers have the other four. Here two members ask
//! again and again, each from five networks, to be told at an address of their
//! own that never answers. Then those two turns are theirs, and the places to wait
//! in as well, and no other member is let in who wants to be told and is not yet:
//! they are told to come again. `docs/spaces.md` says so, "what is bounded". What
//! is held here is that this is all that they are told, and that it is over once the
//! two stop. `oauth/review34_doors_turns.rs` has why it is left so.
//!
//! A network here is a /24, or a /48 of IPv6, so one line at home is one. The two
//! ask from networks that the strangers ask from too, where they are counted
//! apart.
//!
//! The control is the same with the two asking from one network each, for as long as
//! it lasts. Both take three minutes over real connections and are left out of the
//! run for that. The same is held in a moment beside the turns.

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
use space_support::oauth::{Reply, now, unique};
use space_support::syncer::Syncer;
use space_support::{Ill, Over, Person, Server, World, alg, by_members, put_over, start, until};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where an address is asked whether it wants to be told.
const CONFIRM: &str = "xrpc/com.atproto.space.confirmRegistration";
/// For how long Ben goes on asking.
const FOR: Duration = Duration::from_secs(180);
/// How often he does. It is not so often that he uses up his own share.
const EVERY: Duration = Duration::from_secs(8);
/// The networks of the strangers: enough for four turns and two places to wait in
/// for all that time, at 100 seconds and 30 tries each.
const STRANGERS: usize = 16;

/// A delegation token of `who` for a space. It is dated a little ahead, since
/// the server under test has only just started and takes none from before that.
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

/// Asks from a network to be let in for `who`, with this besides.
fn authorize(home: &Server, from: &str, who: &Person, space: &str, more: Value) -> Reply {
    let mut input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
        "delegationToken": sent(who, space),
    });
    put_over(&mut input, more);
    let headers = format!("Content-Type: application/json\r\nX-Forwarded-For: {from}\r\n");
    let method = "com.atproto.space.authorizeSpaceSync";
    home.ask("POST", method, &headers, &input.to_string())
}

/// An address to be told at, and its secret.
fn at(host: &str) -> Value {
    json!({"notify": {"endpoint": format!("https://{host}"), "token": "a secret"}})
}

/// The networks that somebody asks from, the one used longest ago first. Every
/// try counts at the network it is from, also one that is told to come again, so
/// whoever wants a turn all the time goes round.
struct Networks(Mutex<VecDeque<String>>);

impl Networks {
    /// The first so many. An IPv4 network is a /24 here, and one of IPv6 a /48.
    fn first(how_many: usize) -> Networks {
        let all = (0..how_many).map(|n| format!("20.0.{n}.1"));
        Networks(Mutex::new(all.collect()))
    }

    /// Asks from the next of them, and leaves out for good one that has had its
    /// share. `None` if none is left.
    fn ask(&self, asks: impl Fn(&str) -> Reply) -> Option<Reply> {
        let from = self.0.lock().unwrap().pop_front()?;
        let reply = asks(&from);
        if reply.status != 429 {
            self.0.lock().unwrap().push_back(from);
        }
        Some(reply)
    }
}

/// Goes on for as long as this lasts and there is a network to ask from.
fn goes_on(over: &AtomicBool, networks: &Networks, asks: impl Fn(&str) -> Reply) {
    while !over.load(Ordering::SeqCst) {
        let began = Instant::now();
        if networks.ask(&asks).is_none() {
            std::thread::sleep(Duration::from_millis(500));
        }
        // Whoever is sent away at once would only use up their tries.
        std::thread::sleep(Duration::from_millis(500).saturating_sub(began.elapsed()));
    }
}

/// A stranger asks, whose server never answers. One that was asked has another
/// name the next time, since it is remembered for a minute that it did not.
fn stranger(world: &World, home: &Server, space: &str, from: &str) -> Reply {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let host = format!("slow{n}.test");
    let mut cat = Person::new(&format!("cat{n}"), &host);
    cat.did = format!("did:web:{host}");
    world.make(&host, Ill::Slow(Duration::from_secs(13)));
    authorize(home, from, &cat, space, json!({}))
}

/// When Ben, who is a member, was let in with a new address to be told at, which
/// answers at once: in seconds from when he first asked. He asks from his own
/// network again and again, each time about another space. Meanwhile strangers
/// have what strangers may have, and two other members ask from this many
/// networks each, until so many seconds are over.
fn let_in(networks: usize, stop: u64) -> (Vec<u64>, usize) {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let [ben, eve, mal] = ["ben", "eve", "mal"].map(|name| Person::new(name, "away.test"));
    for person in [&ben, &eve, &mal] {
        person.publish(&world);
    }
    let count = usize::try_from(FOR.as_secs() / EVERY.as_secs()).unwrap() + 1;
    let rooms: Vec<String> = (0..count)
        .map(|n| {
            let space = ann.space(&format!("room{n}"));
            let members = [&ben, &eve, &mal].map(|who| (who, true, true));
            home.keep_space(&ann, &space, &by_members(false, false), &members);
            space
        })
        .collect();
    world.does(&format!("https://well.test/{CONFIRM}"), |asked| Told {
        status: 200,
        retry_after: None,
        body: json!({"challenge": asked.json["challenge"]})
            .to_string()
            .into_bytes(),
    });
    for host in ["eve.test", "mal.test"] {
        world.make(host, Ill::Slow(Duration::from_secs(12)));
    }
    // All three are looked up before, so that nobody waits for that.
    for who in [&ben, &eve, &mal] {
        let reply = authorize(&home, "203.0.113.9", who, &rooms[0], json!({}));
        assert_eq!(reply.status, 200, "{}", reply.text());
    }

    // The two ask from where strangers ask as well, and are counted apart there.
    let strangers = Networks::first(STRANGERS);
    let theirs = [0, 1].map(|_| Networks::first(networks));
    let members = [(&eve, "eve.test"), (&mal, "mal.test")];
    let (over, stopped) = (AtomicBool::new(false), AtomicBool::new(false));
    let mut heard = Vec::new();
    std::thread::scope(|scope| {
        let _over = (Over(&over), Over(&stopped));
        // Four have a turn and two wait for the next, and so do one and one of
        // each of the two members.
        for _ in 0..6 {
            let (world, home, over): (&Arc<World>, _, _) = (&world, &home, &over);
            let (space, strangers) = (&rooms[0], &strangers);
            scope.spawn(move || {
                goes_on(over, strangers, |from| stranger(world, home, space, from));
            });
        }
        for ((who, host), networks) in members.into_iter().zip(&theirs) {
            for _ in 0..2 {
                let (home, stopped, space) = (&home, &stopped, &rooms[0]);
                scope.spawn(move || {
                    goes_on(stopped, networks, |from| {
                        authorize(home, from, who, space, at(host))
                    });
                });
            }
        }
        until("the turns are not all taken", || {
            let at = |host: &str| world.count_asked(&format!("https://{host}"));
            at("slow") >= 4 && at("eve.test") > 0 && at("mal.test") > 0
        });
        let began = Instant::now();
        for (n, room) in rooms.iter().enumerate() {
            let due = EVERY * u32::try_from(n).unwrap();
            std::thread::sleep(due.saturating_sub(began.elapsed()));
            if began.elapsed() >= FOR {
                break;
            }
            if began.elapsed().as_secs() >= stop {
                stopped.store(true, Ordering::SeqCst);
            }
            let reply = authorize(&home, "203.0.113.9", &ben, room, at("well.test"));
            match reply.status {
                200 => heard.push(began.elapsed().as_secs()),
                status => assert_eq!(status, 503, "{}", reply.text()),
            }
        }
    });
    let asked = ["https://eve.test", "https://mal.test"].map(|at| world.count_asked(at));
    println!("the two were asked for {asked:?} times");
    println!("of {count} times, let in after so many seconds: {heard:?}");
    (heard, count)
}

/// How often of these he was let in with half a minute gone since they were to stop,
/// or to have had their share: the last of what they asked is over by then.
fn late(heard: &[u64]) -> usize {
    heard.iter().filter(|&&at| at >= 130).count()
}

#[test]
#[ignore = "it takes three minutes: run it with --ignored"]
fn a_member_whom_two_others_at_five_networks_each_held_up_is_let_in_once_they_stop() {
    let (heard, count) = let_in(5, 100);
    assert!(late(&heard) >= 4, "of {count} times: {heard:?}");
}

/// The control: from one network each has its 100 seconds, and then Ben is let
/// in though they go on.
#[test]
#[ignore = "it takes three minutes: run it with --ignored"]
fn a_member_is_let_in_when_two_others_have_had_their_share_at_one_network_each() {
    let (heard, count) = let_in(1, u64::MAX);
    assert!(late(&heard) >= 4, "of {count} times: {heard:?}");
}
