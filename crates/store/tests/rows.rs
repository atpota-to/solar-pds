//! What is kept of an identity on its way, if a file is damaged or was written by another
//! hand: a field that holds another kind of thing than it should is never taken for
//! nothing, since nothing often means that all is well.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
#[path = "common/did.rs"]
mod did;

use did::{NOW, World, away, way_out};
use rusqlite::Connection;
use solarpds_drisl::{Key, Map, Value};
use solarpds_store::{Begun, By, Error, Store};

/// Puts something odd into each field of a row in turn, and gives those for which
/// `is_noticed` says no. The row is as it was afterwards.
fn unnoticed(world: &World, row: &str, is_noticed: impl Fn(&Store) -> bool) -> Vec<String> {
    let beside = Connection::open(world.path()).unwrap();
    let name = format!("{row}{}", world.did);
    let was: Vec<u8> = beside
        .query_row("SELECT value FROM secret WHERE name = ?1", [&name], |row| {
            row.get(0)
        })
        .unwrap();
    let put = |value: &[u8]| {
        beside
            .execute(
                "UPDATE secret SET value = ?2 WHERE name = ?1",
                (&name, value),
            )
            .unwrap()
    };
    let Value::Map(fields) = Value::decode(&was).unwrap() else {
        panic!("no map");
    };
    assert!(!is_noticed(&world.store), "{row} is noticed as it is");
    let mut missed = Vec::new();
    for (field, _) in fields.iter() {
        let mut odd = fields.clone();
        odd.insert(Key(field.0.clone()), Value::Map(Map::new()));
        let mut bytes = Vec::new();
        assert!(Value::Map(odd).encode(&mut bytes));
        put(&bytes);
        if !is_noticed(&world.store) {
            missed.push(field.0.clone());
        }
    }
    put(&was);
    missed
}

/// Every field of every row, with each row holding all that it ever does.
#[test]
fn no_field_of_another_kind_is_taken_for_nothing() {
    let world = World::new("rows-odd");
    let did = world.did.as_str();
    let pass = world.open(&way_out());
    world.store.enter_door(did, &pass, NOW).unwrap().unwrap();
    let is_shut = |store: &Store| {
        // Without the operation, that holds writes back by itself.
        !matches!(store.no_writes(did, NOW), Ok(Some(no)) if no.until.is_some())
    };
    // Whose the end is that is kept beside it is asked only of a run that writes.
    let missed = unnoticed(&world, "still:", is_shut);
    assert_eq!(missed, ["door"]);

    world.store.next_keys_or_new(did).unwrap();
    let missed = unnoticed(&world, "next:", |store| store.next_keys(did).is_err());
    assert!(missed.is_empty(), "{missed:?}");

    let (before, seen) = (world.before(), world.seen());
    world
        .store
        .looked(&before, &seen, Some("a finding"), NOW)
        .unwrap();
    let missed = unnoticed(&world, "known:", |store| store.known(did).is_err());
    assert!(missed.is_empty(), "{missed:?}");

    let code = world.store.new_door_code(did, NOW).unwrap();
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::LetOut(&code)).unwrap();
    for row in ["door:", "operation:"] {
        let missed = unnoticed(&world, row, |store| {
            matches!(store.before(did), Err(Error::Corrupt(_)))
        });
        assert!(missed.is_empty(), "{row} {missed:?}");
    }
}

/// An account that is held back, or whose identity is elsewhere, takes no writes, and one of
/// which that cannot be read takes none either.
#[test]
fn a_write_is_refused_if_it_cannot_be_read_whether_it_may_be() {
    let world = World::new("rows-still");
    let beside = Connection::open(world.path()).unwrap();
    for (kind, value) in [
        ("still:", &b"\xa1\x67run-end\x60"[..]),
        ("still:", b"\x01"),
        ("known:", b"\xa2\x65chain\x40\x67signing\x01"),
        ("known:", b"\x01"),
    ] {
        let name = format!("{kind}{}", world.did);
        beside
            .execute(
                "INSERT OR REPLACE INTO secret (name, value) VALUES (?1, ?2)",
                (&name, value),
            )
            .unwrap();
        assert!(world.post().is_err(), "{value:x?}");
        beside
            .execute("DELETE FROM secret WHERE name = ?1", [&name])
            .unwrap();
        world.post().unwrap();
    }
}

/// An operation that a later version of the program kept, for a command that this one does not
/// know, stops all that is done with the account. The owner can let go of it, and of nothing
/// by that which can be read.
#[test]
fn a_row_that_does_not_read_can_be_let_go_of() {
    for kind in ["operation:", "door:", "still:", "known:"] {
        let world = World::new("rows-let-go");
        let keys = world.store.next_keys_or_new(&world.did).unwrap();
        let beside = Connection::open(world.path()).unwrap();
        let put = |name: &str| {
            beside
                .execute(
                    "INSERT OR REPLACE INTO secret (name, value) VALUES (?1, x'01')",
                    [name],
                )
                .unwrap()
        };
        let other = format!("{kind}did:web:other.example");
        put(&format!("{kind}{}", world.did));
        put(&other);
        let is_stuck = world.store.before(&world.did).is_err() || world.post().is_err();
        assert!(is_stuck, "{kind}");
        assert!(world.store.let_go_of_odd(&world.did).unwrap());
        world.post().unwrap();
        world.store.before(&world.did).unwrap();
        // Another account's stays, and so do keys, whatever is the matter.
        let left: i64 = beside
            .query_row(
                "SELECT count(*) FROM secret WHERE name = ?1",
                [&other],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(left, 1);
        let there = world.store.next_keys(&world.did).unwrap().unwrap();
        assert_eq!(there.signing.public(), keys.signing.public());
    }

    let world = World::new("rows-let-go-nothing");
    world.open(&way_out());
    let code = world.store.new_door_code(&world.did, NOW).unwrap();
    let out = world.signed(&world.ours, away);
    world.keep(&out, By::LetOut(&code)).unwrap();
    let before = world.before();
    assert!(!world.store.let_go_of_odd(&world.did).unwrap());
    assert_eq!(world.before(), before);
}

/// The same for an account that is begun: it is told of, and stands in nobody's way.
#[test]
fn an_account_that_is_begun_and_odd_is_told_of() {
    let mut world = World::elsewhere("rows-begun");
    let keys = solarpds_store::Keys::draw().unwrap();
    world.did = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".into();
    let begun = Begun {
        did: world.did.clone(),
        handle: "new.example.com".into(),
        hostname: "example.com".into(),
        directory: did::PLC.into(),
        operation: vec![0x80],
        signing: keys.signing,
        kem: keys.kem,
    };
    assert!(world.store.begin_account(&begun).unwrap().is_none());
    let missed = unnoticed(&world, "begun-account:", |store| {
        store.broken_begun_accounts().unwrap() == [world.did.as_str()]
            && store.begun_accounts().unwrap().is_empty()
            && store.send_begun_again(&world.did).is_err()
            // Its keys may be what somebody needs, so it is not written over.
            && matches!(store.begin_account(&begun), Err(Error::Begun(_)))
    });
    assert!(missed.is_empty(), "{missed:?}");
}
