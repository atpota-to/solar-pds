//! A space that anybody may read, and strangers in many of the places for those
//! who are told of it, each of whom takes seconds to say that they have heard.
//! The app of a member is told all the same while they do.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use solarpds_server::Told;
use space_support::oauth::{Client, now, sign, unique};
use space_support::syncer::Syncer;
use space_support::{Person, Server, World, alg, by_members, start};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How many strangers there are. Each has a server of their own.
const STRANGERS: usize = 24;

/// How long a slow one takes, and how long all of them would, two at a time.
const SLOW: Duration = Duration::from_secs(2);

/// How long the member's app may wait: what it waits for nobody, and one of
/// them.
const SOON: Duration = Duration::from_secs(8);

/// Whether a stranger is slow to hear the thing that they are told as the
/// so-manieth.
type IsSlow = fn(usize) -> bool;

fn says(body: &serde_json::Value) -> Told {
    Told {
        status: 200,
        retry_after: None,
        body: body.to_string().into_bytes(),
    }
}

/// A service at `host` that confirms, and notes when it is told something.
fn listens(world: &World, host: &str, is_slow: IsSlow, heard: Arc<Mutex<Vec<Instant>>>) {
    world.does(
        &format!("https://{host}/xrpc/com.atproto.space.confirmRegistration"),
        |asked| says(&json!({"challenge": asked.json["challenge"]})),
    );
    let told = AtomicUsize::new(0);
    world.does(
        &format!("https://{host}/xrpc/com.atproto.space.notifySpaceUpdate"),
        move |_| {
            heard.lock().unwrap().push(Instant::now());
            if is_slow(told.fetch_add(1, Ordering::SeqCst)) {
                std::thread::sleep(SLOW);
            }
            says(&json!({}))
        },
    );
}

/// Has the service at `host` told of the space, for this person or for nobody
/// in particular.
fn registers(server: &Server, space: &str, who: Option<&Person>, host: &str, network: usize) {
    let mut input = json!({
        "space": space,
        "credentialKey": Syncer::new(7).credential_key(),
        "notify": {"endpoint": format!("https://{host}"), "token": format!("secret of {host}")},
    });
    if let Some(who) = who {
        let authority = space.split('/').nth(1).unwrap();
        let claims = json!({
            "iss": who.did,
            "sub": space,
            "aud": format!("{authority}#atproto_pds"),
            "iat": now() + 2,
            "exp": now() + 62,
            "jti": unique(),
        });
        let header = json!({
            "typ": "atproto-space-delegation+jwt",
            "alg": alg(&who.key),
            "kid": "#atproto",
        });
        input["delegationToken"] = sign(&who.key, &header, &claims).into();
    }
    let from = format!("X-Forwarded-For: 203.0.{network}.9\r\n");
    let reply = server.ask(
        "POST",
        "com.atproto.space.authorizeSpaceSync",
        &format!("Content-Type: application/json\r\n{from}"),
        &input.to_string(),
    );
    assert_eq!(reply.status, 200, "{host}: {}", reply.text());
}

/// The strangers of one test.
struct Crowd {
    /// Which of the things they are told each is slow to hear.
    is_slow: IsSlow,
    /// Whether they say who they are.
    have_names: bool,
    /// Whether one of them has opened the space in the member's own app, before
    /// the member did.
    is_in_the_app: bool,
}

/// How long the app of a member waits for each of a few writes, behind
/// strangers like these.
fn waits(crowd: &Crowd) -> Vec<Duration> {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let ben = Person::new("ben", "away.test");
    let far = |n| Person::new(&format!("stranger{n}"), "far.test");
    let strangers: Vec<Person> = (0..STRANGERS.div_ceil(4)).map(far).collect();
    for person in strangers.iter().chain([&ben]) {
        person.publish(&world);
    }
    let server = start(&world, "home.test", &[&ann]);
    let space = ann.space("open");
    let members = [(&ben, true, true)];
    server.keep_space(&ann, &space, &by_members(true, false), &members);
    let theirs = Arc::new(Mutex::new(Vec::new()));
    for n in 0..STRANGERS {
        let host = format!("slow{n}.test");
        listens(&world, &host, crowd.is_slow, theirs.clone());
        // Four of each, which is as many as one may have.
        let who = crowd.have_names.then(|| &strangers[n / 4]);
        registers(&server, &space, who, &host, n / 4);
    }
    let heard = Arc::new(Mutex::new(Vec::new()));
    listens(&world, "app.test", |_| false, heard.clone());
    if crowd.is_in_the_app {
        registers(&server, &space, None, "app.test", 201);
    }
    registers(&server, &space, Some(&ben), "app.test", 200);

    let scope = "atproto space:*?authority=*&collection=*";
    let client = Client::public(1);
    let session = server.sign_in(&ann, &client, scope);
    let mut all = Vec::new();
    for n in 0..3 {
        let before = heard.lock().unwrap().len();
        let began = Instant::now();
        let input = json!({
            "space": space, "repo": ann.did, "collection": "com.example.note",
            "rkey": format!("n{n}"),
            "record": {"$type": "com.example.note", "text": "x"},
        });
        let wrote = session.post("com.atproto.space.putRecord", &input);
        assert_eq!(wrote.status, 200, "{}", wrote.text());
        let told = loop {
            let at = heard.lock().unwrap().get(before).copied();
            if let Some(at) = at {
                break at - began;
            }
            assert!(began.elapsed() < 10 * SOON, "it is never told");
            std::thread::sleep(Duration::from_millis(10));
        };
        all.push(told);
    }
    assert!(!theirs.lock().unwrap().is_empty(), "strangers are told too");
    println!("the member's app waits {all:?}");
    all
}

/// Has a crowd not hold up the app of a member.
fn holds_nobody_up(crowd: &Crowd) {
    let all = waits(crowd);
    assert!(all.iter().all(|told| *told < SOON), "{all:?}");
}

#[test]
fn a_members_app_does_not_wait_for_strangers_who_take_their_time() {
    holds_nobody_up(&Crowd {
        is_slow: |_| true,
        have_names: false,
        is_in_the_app: false,
    });
}

/// Who was quick the last time is not for that quick the next.
#[test]
fn nor_for_those_who_do_so_every_other_time() {
    holds_nobody_up(&Crowd {
        is_slow: |n| n % 2 == 1,
        have_names: false,
        is_in_the_app: false,
    });
}

/// A DID costs nothing, so having said who they are makes nobody less of a
/// stranger.
#[test]
fn nor_for_those_who_say_who_they_are() {
    holds_nobody_up(&Crowd {
        is_slow: |_| true,
        have_names: true,
        is_in_the_app: false,
    });
}

/// An app has one address for all of its people, and is there for the member all
/// the same.
#[test]
fn nor_if_a_stranger_opened_the_space_in_that_app_first() {
    holds_nobody_up(&Crowd {
        is_slow: |_| true,
        have_names: false,
        is_in_the_app: true,
    });
}
