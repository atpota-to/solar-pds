//! Many people write from other servers in a space here where anyone may, or
//! which an app manages: nobody of them is on a list. They have six hundred
//! notices an hour between them, and all such spaces here have three thousand.

use super::round::tests::{CHECK, REPO_UPDATE, says, writers};
use crate::oauth_support::{Reply, now};
use crate::space::caller::tests::{Here, start};
use crate::space_support::{Person, World, by_members};
use serde_json::json;
use solarpds_syntax::Tid;
use std::cell::Cell;
use std::sync::Arc;
use std::time::Duration;

/// Ann, who keeps an open space at home, and as many others elsewhere.
struct Crowd {
    /// The internet.
    world: Arc<World>,
    /// Ann's server.
    home: Here,
    /// Who keeps the space.
    ann: Person,
    /// The space.
    space: String,
    /// How many revisions there have been.
    revs: Cell<u64>,
}

/// Starts it.
fn crowd() -> Crowd {
    let world = World::new();
    let ann = Person::new("ann", "home.test");
    let home = start(&world, "home.test", &[&ann]);
    let space = ann.space("open");
    home.server
        .keep_space(&ann, &space, &by_members(true, true), &[]);
    Crowd {
        world,
        home,
        ann,
        space,
        revs: Cell::new(0),
    }
}

impl Crowd {
    /// Somebody elsewhere, on a server of their own.
    fn person(&self, name: &str) -> Person {
        let who = Person::new(name, &format!("{name}.test"));
        who.publish(&self.world);
        who
    }

    /// What the server of `who` says to tell that they have written in
    /// `space`: its headers and its body, and the revision.
    fn word(&self, who: &Person, space: &str) -> (String, String, Tid) {
        self.revs.set(self.revs.get() + 1);
        let at = (now() - 1000) * 1_000_000 + self.revs.get();
        let rev = Tid::from_parts(at, 0).unwrap();
        let aud = format!("{}#atproto_pds", self.ann.did);
        let token = who.service_token(&aud, REPO_UPDATE, json!({}));
        let headers = format!("Content-Type: application/json\r\n{token}");
        let body = json!({
            "space": space,
            "repo": who.did,
            "repoRev": rev.to_string(),
            "data": {"$bytes": "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk"},
        });
        (headers, body.to_string(), rev)
    }

    /// The server of `who` says that they have written in `space`.
    fn tell(&self, who: &Person, space: &str) -> (Reply, Tid) {
        let (headers, body, rev) = self.word(who, space);
        let server = &self.home.server;
        (server.ask("POST", REPO_UPDATE, &headers, &body), rev)
    }

    /// Whether Ann's server knows that `who` is at this revision.
    fn has_heard(&self, who: &Person, rev: Tid) -> bool {
        writers(&self.home, &self.space).contains(&(who.did.clone(), rev.to_string()))
    }
}

/// The site says every ninety seconds of whoever has it open that they are
/// there, which is a write. So twenty people who only look on are eight
/// hundred notices an hour.
#[test]
fn twenty_people_who_have_the_site_open_are_heard_all_through_the_hour() {
    let crowd = crowd();
    let people: Vec<Person> = (0..20).map(|n| crowd.person(&format!("p{n}"))).collect();
    let mut unheard = Vec::new();
    for beat in 0..40 {
        for who in &people {
            let (reply, rev) = crowd.tell(who, &crowd.space);
            if !crowd.has_heard(who, rev) {
                let after = reply.header("retry-after").map(str::to_owned);
                unheard.push((beat * 90 / 60, reply.status, after));
            }
            crowd.home.memory.skip_ms(90_000 / 20);
        }
    }
    let first = unheard.first().cloned();
    assert_eq!(
        unheard.len(),
        0,
        "of 800, and the first (minute): {first:?}"
    );
}

/// Mallory has one account and may do no more than anybody. She has her
/// server say six hundred times that she wrote.
#[test]
fn one_stranger_shuts_nobody_out_who_writes_in_the_space_already() {
    let crowd = crowd();
    let (ben, mallory) = (crowd.person("ben"), crowd.person("mallory"));
    let (reply, rev) = crowd.tell(&ben, &crowd.space);
    assert_eq!(reply.status, 200);
    assert!(crowd.has_heard(&ben, rev));
    for _ in 0..600 {
        crowd.tell(&mallory, &crowd.space);
    }
    let (reply, rev) = crowd.tell(&ben, &crowd.space);
    let after = reply.header("retry-after").map(str::to_owned);
    assert!(
        crowd.has_heard(&ben, rev),
        "{}, come back after {after:?}: {}",
        reply.status,
        reply.text()
    );
}

/// Nor need she name the space, or one that there is: two accounts are enough
/// for all the spaces on the server that have no list.
#[test]
fn two_strangers_who_name_spaces_that_are_not_there_shut_nobody_out() {
    let crowd = crowd();
    let ben = crowd.person("ben");
    assert_eq!(crowd.tell(&ben, &crowd.space).0.status, 200);
    let two = [crowd.person("mallory"), crowd.person("oscar")];
    for n in 0..3000 {
        let nowhere = crowd.ann.space(&format!("nowhere{}", n % 5));
        crowd.tell(&two[n % 2], &nowhere);
    }
    let (reply, rev) = crowd.tell(&ben, &crowd.space);
    let after = reply.header("retry-after").map(str::to_owned);
    assert!(
        crowd.has_heard(&ben, rev),
        "{}, come back after {after:?}: {}",
        reply.status,
        reply.text()
    );
}

/// Five people of one server, which sends each word as it is written and not
/// one after the other, as the reference does. They answer the same question
/// in a space that an app manages, which takes a third of a second to say
/// that they may.
#[test]
fn five_people_of_one_server_who_write_at_the_same_moment_are_all_heard() {
    let mut crowd = crowd();
    crowd.space = crowd.ann.space("managed");
    let policy = json!({
        "$type": "com.atproto.managedspace.policy",
        "managingApp": "did:web:manager.test#access",
    });
    let server = &crowd.home.server;
    server.keep_space(&crowd.ann, &crowd.space, &policy, &[]);
    let document = json!({
        "id": "did:web:manager.test",
        "service": [{
            "id": "#access",
            "type": "SpaceManager",
            "serviceEndpoint": "https://manager.test",
        }],
    });
    let at = "https://manager.test/.well-known/did.json";
    crowd.world.put(at, document.to_string());
    crowd.world.does(CHECK, |_| {
        std::thread::sleep(Duration::from_millis(300));
        says(200, json!({"read": true, "write": true}))
    });
    let people: Vec<Person> = (0..5).map(|n| crowd.person(&format!("p{n}"))).collect();
    // Everybody has written before, one after the other.
    for who in &people {
        assert_eq!(crowd.tell(who, &crowd.space).0.status, 200);
    }
    let words: Vec<_> = people
        .iter()
        .map(|who| crowd.word(who, &crowd.space))
        .collect();
    let answers: Vec<u16> = std::thread::scope(|scope| {
        let sent: Vec<_> = words
            .iter()
            .map(|(headers, body, _)| {
                scope.spawn(move || server.ask("POST", REPO_UPDATE, headers, body).status)
            })
            .collect();
        sent.into_iter().map(|one| one.join().unwrap()).collect()
    });
    assert_eq!(answers, [200; 5]);
}
