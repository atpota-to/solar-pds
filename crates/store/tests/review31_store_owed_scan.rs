//! The question that is asked with the store in hand after every commit to a
//! public repo, whether anything is owed to the hosts of spaces, goes through
//! every repo in every space that the store has ever had, though none is owed.
//!
//! The server asks it through `Notifier::heard`, for each datagram that a
//! commit sends (`crates/server/src/serve.rs`, `Shared::news`). Everybody else
//! waits for the store meanwhile.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use rusqlite::Connection;
use solarpds_store::Store;
use solarpds_store::space::Outcome;
use space_support::{ALICE, START, account, make_tables};
use std::time::{Duration, Instant};

/// The shortest of many tries at asking, with nothing owed.
fn asking(store: &Store) -> Duration {
    (0..25)
        .map(|_| {
            let began = Instant::now();
            assert!(store.space_owed(1).unwrap().is_empty());
            began.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
fn whether_anything_is_owed_does_not_take_longer_the_more_repos_there_are() {
    let dir = TempDir::new("owed-scan");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    make_tables(&store, &alice);
    for owed in store.space_owed(10).unwrap() {
        store.space_outcome(&owed, Outcome::Told, START).unwrap();
    }
    // Repos whose hosts have been told, as nearly all have.
    let conn = Connection::open(&db).unwrap();
    let grow = |from: u32, to: u32| {
        conn.execute_batch(&format!(
            "BEGIN;
             WITH RECURSIVE n(i) AS (SELECT {from} UNION ALL SELECT i + 1 FROM n WHERE i < {to})
             INSERT INTO space (uri) SELECT 'at:space/did:web:h' || i || '.test/com.example.room/a'
             FROM n;
             INSERT INTO space_repo (space, account, rows, rev, data, ops, told)
             SELECT s.id, {account}, 1000000 + s.id, 5, zeroblob(32), 0, 5
             FROM space s WHERE NOT EXISTS (SELECT 1 FROM space_repo r WHERE r.space = s.id);
             COMMIT;",
            account = alice.id
        ))
        .unwrap();
    };
    grow(1, 1_000);
    let few = asking(&store);
    grow(1_001, 100_000);
    let many = asking(&store);
    println!("{few:?} with a thousand repos, {many:?} with a hundred thousand");
    assert!(
        many < few * 10,
        "{few:?} with a thousand repos and {many:?} with a hundred thousand, and nothing is owed"
    );
}
