//! Every order in which a credential can be taken back, used, and somebody
//! here can write for the first time in the space it is for: what was taken
//! back opens nothing from then on, whichever account the word was sent to,
//! and word from anybody else changes nothing.

use super::caller::tests::{Here, start};
use super::review32_leaks_forged::network;
use crate::oauth_support::{Reply, now};
use crate::space_support::syncer::{Mac, Syncer};
use crate::space_support::{Person, World};
use serde_json::{Value, json};
use solarpds_store::PowerState;
use solarpds_syntax::SpaceRef;
use std::sync::Arc;

/// Where word of credentials taken back goes.
const REVOKED: &str = "com.atproto.space.notifyCredentialsRevoked";

/// Two who live here, and two elsewhere who keep spaces.
struct Cast {
    world: Arc<World>,
    here: Here,
    ben: Person,
    cat: Person,
    eve: Person,
    mal: Person,
}

/// Starts it all.
fn cast() -> Cast {
    let world = World::new();
    let [ben, cat] = ["ben", "cat"].map(|name| Person::new(name, "home.test"));
    let [eve, mal] = ["eve", "mal"].map(|name| {
        let person = Person::new(name, "away.test");
        person.publish(&world);
        person
    });
    let here = start(&world, "home.test", &[&ben, &cat]);
    Cast {
        world,
        here,
        ben,
        cat,
        eve,
        mal,
    }
}

impl Cast {
    /// Writes a record of someone here into a space.
    fn write(&self, who: &Person, space: &str) {
        let note = json!({"$type": "com.example.note", "text": "private"});
        self.here
            .server
            .write(who, space, "com.example.note/a", &note);
    }

    /// Has `by` say to `to` that these were taken back for `space`.
    fn take_back(&self, by: &Person, to: &Person, space: &str, ids: &[&str]) -> Reply {
        let token = by.service_token(&to.did, REVOKED, json!({}));
        let headers = format!("Content-Type: application/json\r\n{}{token}", network(1));
        let body = json!({"space": space, "credentials": ids}).to_string();
        self.here.server.ask("POST", REVOKED, &headers, &body)
    }

    /// Reads what someone has in a space of Eve's.
    fn read(&self, syncer: &Syncer, who: &Person, space: &str) -> Reply {
        let headers = format!(
            "{}{}{}",
            network(2),
            syncer.headers(&who.did),
            syncer.accept(Mac::Commit)
        );
        let target = format!(
            "com.atproto.space.getLatestCommit?space={space}&repo={}",
            who.did
        );
        self.here.server.ask("GET", &target, &headers, "")
    }

    /// Holds that a credential is refused as one that was taken back.
    fn is_refused(&self, syncer: &Syncer, who: &Person, space: &str, when: &str) {
        let reply = self.read(syncer, who, space);
        assert_eq!(
            reply.error(),
            (401, "CredentialRevoked".into()),
            "{when}: {}",
            reply.text()
        );
    }

    /// Opens and closes writes.
    fn power(&self, state: PowerState) {
        let store = self.here.server.store();
        store.set_power(state, None, now() * 1_000_000).unwrap();
    }
}

/// A credential that Eve gave for a space, by its id.
fn given(eve: &Person, space: &str, more: Value) -> Syncer {
    let mut syncer = Syncer::new(1);
    syncer.forge(eve, space, more);
    syncer
}

/// Before anybody here has written, sent to one, and then the other writes
/// first. Before that nothing tells it from any other.
#[test]
fn taken_back_before_the_first_write_it_opens_nothing_of_anybody() {
    let cast = cast();
    let space = cast.eve.space("room");
    let one = given(&cast.eve, &space, json!({"jti": "one"}));
    let two = given(&cast.eve, &space, json!({"jti": "two"}));
    // It was used already, for nothing, and is remembered as good.
    let before = cast.read(&one, &cast.ben, &space);
    assert_eq!(before.error(), (400, "RepoNotFound".into()));
    let reply = cast.take_back(&cast.eve, &cast.cat, &space, &["one"]);
    assert_eq!((reply.status, reply.text()), (200, String::new()));
    cast.is_refused(&one, &cast.ben, &space, "with no repo");
    for who in [&cast.ben, &cast.cat] {
        cast.write(who, &space);
        cast.is_refused(&one, who, &space, "after the first write");
        assert_eq!(cast.read(&two, who, &space).status, 200);
    }
    // All of it goes away again, and comes back.
    for who in [&cast.ben, &cast.cat] {
        let account = cast.here.server.account(who);
        let store = cast.here.server.store();
        let space = SpaceRef::new(&space).unwrap();
        store
            .space_clear(&account, space, &|_| true, now() * 1_000_000)
            .unwrap();
    }
    cast.is_refused(&one, &cast.ben, &space, "after all was cleared");
    cast.write(&cast.ben, &space);
    cast.is_refused(&one, &cast.ben, &space, "after a second first write");
    // It holds for as long as the credential could.
    cast.here.memory.skip_ms(60 * 60 * 1000);
    let late = given(
        &cast.eve,
        &space,
        json!({"jti": "one", "iat": now(), "exp": now() + 3600}),
    );
    cast.is_refused(&late, &cast.ben, &space, "an hour later");
}

/// While the first record is being written: whichever comes first, it is
/// refused once both are done, and after a restart too if somebody had
/// written by the time the word was taken.
#[test]
fn taken_back_while_somebody_first_writes_it_opens_nothing() {
    let cast = cast();
    for n in 0..60 {
        let space = cast.eve.space(&format!("room{n}"));
        let one = given(&cast.eve, &space, json!({"jti": "one"}));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_micros(200 * (n % 12)));
                cast.write(&cast.ben, &space);
            });
            scope.spawn(|| {
                let reply = cast.take_back(&cast.eve, &cast.cat, &space, &["one"]);
                assert_eq!(reply.status, 200, "{}", reply.text());
            });
        });
        cast.is_refused(&one, &cast.ben, &space, "both are done");
    }
}

/// After it was used, sent to a neighbour or to one who is not active, and
/// across a restart.
#[test]
fn taken_back_after_it_was_used_it_opens_nothing_after_a_restart_either() {
    let mut cast = cast();
    let space = cast.eve.space("room");
    cast.write(&cast.ben, &space);
    let one = given(&cast.eve, &space, json!({"jti": "one"}));
    assert_eq!(cast.read(&one, &cast.ben, &space).status, 200);
    cast.here.server.deactivate(&cast.cat);
    let reply = cast.take_back(&cast.eve, &cast.cat, &space, &["one"]);
    assert_eq!(reply.status, 200, "{}", reply.text());
    cast.is_refused(&one, &cast.ben, &space, "at once");
    cast.here.restart();
    cast.is_refused(&one, &cast.ben, &space, "after a restart");
    let store = cast.here.server.store();
    store.activate(&cast.cat.did, now() * 1_000_000).unwrap();
    cast.write(&cast.cat, &space);
    cast.is_refused(&one, &cast.cat, &space, "in the neighbour's");
}

/// While writes are closed: refused at once, and whoever sent the word is told
/// to say it again. It is refused still when they are open again.
#[test]
fn taken_back_while_writes_are_closed_it_opens_nothing_from_then_on() {
    let cast = cast();
    let (space, new) = (cast.eve.space("room"), cast.eve.space("new"));
    cast.write(&cast.ben, &space);
    let one = given(&cast.eve, &space, json!({"jti": "one"}));
    let ahead = given(&cast.eve, &new, json!({"jti": "one"}));
    assert_eq!(cast.read(&one, &cast.ben, &space).status, 200);
    cast.power(PowerState::WindingDown);
    let reply = cast.take_back(&cast.eve, &cast.ben, &space, &["one"]);
    assert_eq!(reply.status, 503, "{}", reply.text());
    assert!(reply.header("retry-after").is_some());
    assert_eq!(
        cast.take_back(&cast.eve, &cast.ben, &new, &["one"]).status,
        200
    );
    cast.is_refused(&one, &cast.ben, &space, "while they are closed");
    cast.power(PowerState::Awake);
    cast.is_refused(&one, &cast.ben, &space, "once they are open");
    cast.write(&cast.ben, &new);
    cast.is_refused(&ahead, &cast.ben, &new, "the first write after that");
}

/// Word from anybody but the authority, or for another space of hers, or for
/// a space of his own with the same ids, leaves her credential as good as it
/// was.
#[test]
fn word_of_another_authority_or_for_another_space_changes_nothing() {
    let cast = cast();
    let space = cast.eve.space("room");
    let one = given(&cast.eve, &space, json!({"jti": "one"}));
    let is_good = |when: &str| {
        let reply = cast.read(&one, &cast.ben, &space);
        assert_ne!(reply.status, 401, "{when}: {}", reply.text());
        reply.status
    };
    for written in [false, true] {
        if written {
            cast.write(&cast.ben, &space);
        }
        let when = format!("written: {written}");
        let reply = cast.take_back(&cast.mal, &cast.ben, &space, &["one"]);
        assert_eq!(reply.error(), (403, "Forbidden".into()));
        for other in [cast.mal.space("room"), cast.eve.space("other")] {
            let by = if other.contains(&cast.mal.did) {
                &cast.mal
            } else {
                &cast.eve
            };
            let reply = cast.take_back(by, &cast.ben, &other, &["one"]);
            assert_eq!(reply.status, 200, "{}", reply.text());
            assert_eq!(is_good(&when), if written { 200 } else { 400 });
        }
        // Signed by him in her name.
        let forger = Person {
            did: cast.eve.did.clone(),
            ..Person::new("mal", "away.test")
        };
        let reply = cast.take_back(&forger, &cast.ben, &space, &["one"]);
        assert!([401, 503].contains(&reply.status), "{}", reply.text());
        assert_eq!(is_good(&when), if written { 200 } else { 400 });
        cast.here.memory.skip_ms(61_000);
    }
    // One with no id could never be taken back, and is none.
    let none = given(&cast.eve, &space, json!({"jti": null}));
    assert_eq!(cast.read(&none, &cast.ben, &space).status, 401);
    let empty = given(&cast.eve, &space, json!({"jti": ""}));
    assert_eq!(cast.read(&empty, &cast.ben, &space).status, 401);
    cast.world.asked();
}

/// Someone who keeps a large space takes back, in three notices, all that she
/// gave in the last hour, and is told 200 each time. Then somebody here writes
/// in the space for the first time. None of them opens it.
#[test]
fn all_that_was_said_to_be_taken_back_is() {
    let cast = cast();
    let space = cast.eve.space("room");
    let ids: Vec<String> = (0..300).map(|n| format!("credential-{n}")).collect();
    // To be told that there is no room for more is as good: then it is known.
    let mut kept = Vec::new();
    for (at, some) in ids.chunks(100).enumerate() {
        let some: Vec<&str> = some.iter().map(String::as_str).collect();
        let reply = cast.take_back(&cast.eve, &cast.ben, &space, &some);
        match reply.status {
            200 => kept.extend(at * 100..(at + 1) * 100),
            429 => assert!(reply.header("retry-after").is_some()),
            other => panic!("{other}: {}", reply.text()),
        }
    }
    assert!(!kept.is_empty());
    cast.write(&cast.ben, &space);
    let opens: Vec<usize> = [0, 50, 99, 100, 150, 299]
        .into_iter()
        .filter(|n| kept.contains(n))
        .filter(|n| {
            let one = given(&cast.eve, &space, json!({"jti": ids[*n]}));
            cast.read(&one, &cast.ben, &space).status == 200
        })
        .collect();
    assert!(
        opens.is_empty(),
        "these were taken back, that was answered with 200, and they open the repo: {opens:?}"
    );
}
