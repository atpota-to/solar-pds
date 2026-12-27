//! Everybody who is on the list of a space here, may write in it and was never
//! heard of has a chance to be asked after a start, however many other spaces
//! there are.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_testkit::Rng;
use space_support::{ALICE, START, uri};
use space_world::{MEMBERS, world};
use std::collections::BTreeSet;

/// How many a server asks after a start: see `round.rs`.
const AT_ONCE: usize = 64;

/// How many of two hundred who are on the list of a space are asked at least
/// once in so many starts, if people here had written in so many spaces
/// elsewhere before it was made.
fn asked(elsewhere: u32, starts: u32, is_web: bool) -> usize {
    let w = world(&format!("owed-unheard-{elsewhere}-{is_web}"));
    w.create(&uri(ALICE, "first"), MEMBERS, START);
    w.conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
             INSERT INTO space (uri) SELECT 'at:space/did:web:n' || i || '.test/a.b.c/d' FROM n
             WHERE ?1 > 0",
            [elsewhere],
        )
        .unwrap();
    let own = uri(ALICE, "own");
    w.create(&own, MEMBERS, START);
    let mut rng = Rng::new(32);
    for _ in 0..200 {
        let letters = b"abcdefghijklmnopqrstuvwxyz234567";
        let id: String = (0..24)
            .map(|_| char::from(letters[rng.index(32)]))
            .collect();
        let did = if is_web {
            format!("did:web:{id}.test")
        } else {
            format!("did:plc:{id}")
        };
        w.conn
            .execute(
                "INSERT INTO space_member (space, did, read, write) VALUES (?1, ?2, 1, 1)",
                (w.id(&own), did),
            )
            .unwrap();
    }
    let mut asked = BTreeSet::new();
    for _ in 0..starts {
        let some = w
            .store
            .space_members_unheard(rng.next_u64(), AT_ONCE)
            .unwrap();
        assert_eq!(some.len(), AT_ONCE);
        asked.extend(some.into_iter().map(|one| one.did));
    }
    asked.len()
}

#[test]
fn whoever_was_never_heard_of_is_asked_after_some_start() {
    // With no other spaces, thirty starts are enough for all of them.
    assert_eq!(asked(0, 30, false), 200);
    // A hundred spaces that people here write in, which are elsewhere, and
    // have no list here.
    let now = asked(100, 100, false);
    assert_eq!(now, 200, "in a hundred starts");
}

#[test]
fn whoever_has_another_kind_of_did_is_asked_after_some_start() {
    let now = asked(0, 100, true);
    assert_eq!(now, 200, "in a hundred starts");
}

/// A list with one person on it is found as often as one with thousands.
#[test]
fn a_short_list_has_its_turn_beside_a_long_one() {
    let w = world("owed-unheard-short");
    let (long, short) = (uri(ALICE, "long"), uri(ALICE, "short"));
    for uri in [&long, &short] {
        w.create(uri, MEMBERS, START);
    }
    w.conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000)
             INSERT INTO space_member (space, did, read, write)
             SELECT ?1, 'did:web:n' || i || '.test', 1, 1 FROM n
             UNION ALL SELECT ?2, 'did:web:alone.test', 1, 1",
            (w.id(&long), w.id(&short)),
        )
        .unwrap();
    let mut rng = Rng::new(7);
    let times = (0..100).filter(|_| {
        let some = w.store.space_members_unheard(rng.next_u64(), AT_ONCE);
        some.unwrap().iter().any(|one| one.space == short)
    });
    let times = times.count();
    assert!((35..=65).contains(&times), "{times} of a hundred");
}
