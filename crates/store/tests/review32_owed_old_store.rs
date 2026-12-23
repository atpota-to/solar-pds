//! A store whose tables for spaces were made by commit 51f6265, before there
//! were indexes of what is owed, is brought up to date when it is opened, as
//! `docs/store.md` says of any that older code made.
//!
//! Its tables and columns are the same and so is the number of their version.
//! So the two indexes are taken away here, which leaves what that commit makes:
//! seen with a store that its own code had made.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use rusqlite::{Connection, StatementStatus};
use solarpds_store::Store;
use space_support::{ALICE, FAR, START, account, make_tables, put, record, space, uri};

const INDEXES: &str = "SELECT count(*) FROM sqlite_schema
     WHERE type = 'index' AND name IN ('space_repo_owed', 'space_listener_owed')";

#[test]
fn a_store_from_before_the_indexes_of_what_is_owed_gets_them() {
    let dir = TempDir::new("owed-old-store");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    make_tables(&store, &alice);
    drop(store);
    let conn = Connection::open(&db).unwrap();
    let count = || -> i64 { conn.query_row(INDEXES, [], |r| r.get(0)).unwrap() };
    assert_eq!(count(), 2);
    conn.execute_batch("DROP INDEX space_repo_owed; DROP INDEX space_listener_owed")
        .unwrap();
    // A thousand repos of which nothing is owed.
    conn.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
         INSERT INTO space (uri) SELECT 'at:space/did:web:n' || i || '.test/a.b.c/d' FROM n;
         INSERT INTO space_repo (space, account, rows, rev, data, ops, told)
         SELECT id, 1, 1000 + id, 1, zeroblob(32), 1, 1 FROM space WHERE uri LIKE '%.test/a.b.c/d'",
    )
    .unwrap();

    // It is opened by this program, and written in.
    let store = Store::open(&db).unwrap();
    let bytes = record("com.example.note", "later", &[]);
    let first = uri(FAR, "first");
    let write = [put("com.example.note/later", &bytes)];
    store
        .space_write(&alice, space(&first), &write, START)
        .unwrap()
        .unwrap();

    // What the server asks after every commit to a public repo.
    let mut asked = conn
        .prepare(
            "SELECT id FROM space_repo WHERE (told IS NULL OR told < rev)
             AND (tries < 8 OR owed_since IS NOT 0)",
        )
        .unwrap();
    let owed = asked.query_map([], |r| r.get::<_, i64>(0)).unwrap().count();
    let steps = asked.get_status(StatementStatus::VmStep);
    assert_eq!(
        (count(), owed),
        (2, 1),
        "it has none of the indexes, and it takes {steps} steps to find what is owed"
    );
}
