//! Someone writes in a space before they are let in, or before there is such
//! a space, and is heard once they are. Both servers are real ones, and all
//! of it is what an app asks of them: an app that makes a group's rooms, lets
//! somebody in, and looks at once whether they are there.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::{EVERYTHING, Own, target};
use serde_json::json;
use space_support::oauth::{Client, now};
use space_support::syncer::Syncer;
use space_support::{Person, Server, Session, World, by_members, start};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where the group's server is told of what is written.
const HOST: &str = "https://group.test/xrpc/com.atproto.space.notifyRepoUpdate";

/// How soon somebody is heard who is heard at once. The least that anything
/// is put off for is half a minute.
const AT_ONCE: Duration = Duration::from_secs(10);

/// The group on one server, and Sam on another.
struct Scene {
    /// The internet.
    world: Arc<World>,
    /// The group's server.
    host: Server,
    /// Sam's.
    guest: Server,
    /// The group.
    group: Person,
    /// Someone who joins it.
    sam: Person,
    /// The group's space, whether or not it is there.
    space: String,
}

impl Scene {
    /// Sets it up. There is no space yet.
    fn new() -> Scene {
        let world = World::new();
        let group = Person::new("group", "group.test");
        let sam = Person::new("sam", "sam.test");
        let host = start(&world, "group.test", &[&group]);
        let guest = start(&world, "sam.test", &[&sam]);
        let space = group.space("rooms");
        Scene {
            world,
            host,
            guest,
            group,
            sam,
            space,
        }
    }

    /// The group's own app, which may make spaces and say who is in them.
    fn office<'a>(&'a self, app: &'a Client) -> Session<'a> {
        let scope = format!("{EVERYTHING}&manage=create&manage=update");
        self.host.sign_in(&self.group, app, &scope)
    }

    /// Makes the space, which nobody but its members may read or write in.
    fn makes(&self, office: &Session<'_>) {
        let made = office.post(
            "com.atproto.space.createSpace",
            &json!({
                "spaceType": "com.example.room",
                "skey": "rooms",
                "policy": by_members(false, false),
            }),
        );
        assert_eq!(made.status, 200, "{}", made.text());
        assert_eq!(made.json()["space"], self.space);
    }

    /// Lets Sam in.
    fn lets_in(&self, office: &Session<'_>) {
        let put = office.post(
            "com.atproto.memberspace.putMembers",
            &json!({
                "space": self.space,
                "members": [{"did": self.sam.did, "read": true, "write": true}],
            }),
        );
        assert_eq!(put.status, 200, "{}", put.text());
    }

    /// The revision that whoever reads the space is told Sam's repo is at.
    fn known(&self) -> Option<String> {
        let mut reader = Syncer::new(3);
        reader.forge(&self.group, &self.space, json!({"iat": now() - 60}));
        let page = target("listWriters", &[("space", &self.space)]);
        let page = reader.read_host(&self.host, &self.group, &page);
        assert_eq!(page.status, 200, "{}", page.text());
        let page = page.json();
        let repos = page["repos"].as_array().unwrap().iter();
        let mut his = repos.filter(|one| one["repo"] == self.sam.did);
        his.next()
            .map(|one| one["repoRev"].as_str().unwrap().to_owned())
    }

    /// Waits until the group's server has been told so often, and has said
    /// what it says to that.
    fn told(&self, times: usize) {
        let began = Instant::now();
        while self.world.count_asked(HOST) < times {
            assert!(began.elapsed() < AT_ONCE, "nobody is told");
            std::thread::sleep(Duration::from_millis(5));
        }
        // What comes of it is written down a moment later.
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(self.world.count_asked(HOST), times, "it is told again");
        self.world.asked();
    }

    /// Sam writes, and is heard at once.
    fn is_heard(&self, his: &Own<'_>, text: &str) {
        let began = Instant::now();
        his.put("one", text);
        let rev = his.commit()["rev"].as_str().unwrap().to_owned();
        while self.known().as_ref() != Some(&rev) {
            assert!(began.elapsed() < AT_ONCE, "{text} is not heard");
            std::thread::sleep(Duration::from_millis(20));
        }
        self.told(1);
    }
}

#[test]
fn who_wrote_before_they_were_let_in_is_heard_with_what_they_write_next() {
    let scene = Scene::new();
    let (ours, his) = (Client::public(1), Client::public(2));
    let office = scene.office(&ours);
    scene.makes(&office);
    let his = Own::of(&scene.guest, &scene.sam, &his, &scene.space);
    // He knocks, more than once, and each time he is told nothing: his own
    // server has taken it. The group's has not.
    for text in ["hello?", "is anybody there?"] {
        his.put("one", text);
        scene.told(1);
        assert_eq!(scene.known(), None);
    }
    scene.lets_in(&office);
    scene.is_heard(&his, "hello");
    scene.is_heard(&his, "hello again");
}

#[test]
fn who_wrote_before_there_was_a_space_is_heard_with_what_they_write_next() {
    let scene = Scene::new();
    let (ours, his) = (Client::public(1), Client::public(2));
    let his = Own::of(&scene.guest, &scene.sam, &his, &scene.space);
    for text in ["hello?", "is anybody there?"] {
        his.put("one", text);
        scene.told(1);
    }
    let office = scene.office(&ours);
    scene.makes(&office);
    scene.lets_in(&office);
    assert_eq!(scene.known(), None);
    scene.is_heard(&his, "hello");
    scene.is_heard(&his, "hello again");
}

#[test]
fn who_is_let_in_is_heard_whatever_else_their_server_could_not_get_rid_of_there() {
    let scene = Scene::new();
    let (ours, his) = (Client::public(1), Client::public(2));
    let office = scene.office(&ours);
    // Another space of the group's is left to an app that is gone, and Sam
    // has written there.
    let gone = office.post(
        "com.atproto.space.createSpace",
        &json!({
            "spaceType": "com.example.room",
            "skey": "gone",
            "policy": {
                "$type": "com.atproto.managedspace.policy",
                "managingApp": "did:web:gone.test#access",
            },
        }),
    );
    assert_eq!(gone.status, 200, "{}", gone.text());
    let there = scene.group.space("gone");
    let elsewhere = Own::of(&scene.guest, &scene.sam, &his, &there);
    elsewhere.put("one", "is this on?");
    scene.told(1);
    scene.makes(&office);
    scene.lets_in(&office);
    let his = Own {
        session: elsewhere.session,
        did: elsewhere.did,
        space: scene.space.clone(),
    };
    scene.is_heard(&his, "hello");
    scene.is_heard(&his, "hello again");
}
