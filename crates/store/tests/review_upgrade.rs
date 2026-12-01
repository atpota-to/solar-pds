//! Second review: the schema upgrade. Copy into `crates/store/tests/` to run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir};
use solarpds_store::{ImportOptions, Store};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

/// FINDING (minor, new): a store made by the first version can no longer be
/// opened, even to read it, while another process is writing to it. The
/// upgrade to version 2 takes the write lock, waits SQLite's default five
/// seconds for it, and fails with "database is locked". Before, opening a
/// store to read it never needed the write lock: in write-ahead mode readers
/// do not wait for a writer.
///
/// The writer here holds the lock for six seconds. An import is one
/// transaction, so an import of a large repo by the first version (or a
/// slow upgrade of a large store by a second process of this version, on a
/// slow board) holds it for longer than that.
#[test]
fn a_first_version_store_opens_for_reading_while_another_process_writes() {
    let dir = TempDir::new("review2-upgrade-locked");
    let path = dir.file("s.db");
    let repo = Repo::build(DID, 50, 3);
    let mut store = Store::open(&path).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    drop(store);
    // Back to how the first version left a store, as the existing upgrade
    // test does it.
    let conn = rusqlite::Connection::open(&path).unwrap();
    // Changed from the reviewer's: the schema has two more versions since.
    conn.execute_batch(
        "DROP INDEX node_by_rev; DROP INDEX record_by_rev;
         DROP TABLE event; ALTER TABLE account DROP COLUMN signing_key;
         DROP TABLE record_blob; DROP TABLE blob; DROP INDEX account_by_handle;
         ALTER TABLE account DROP COLUMN handle; ALTER TABLE account DROP COLUMN did_doc;
         PRAGMA user_version = 1;",
    )
    .unwrap();
    // Another process is in the middle of writing.
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(6));
        conn.execute_batch("COMMIT").unwrap();
    });
    let began = Instant::now();
    let opened = Store::open_existing(&path).and_then(|store| {
        store.account(DID)?;
        Ok(())
    });
    let took = began.elapsed();
    writer.join().unwrap();
    // Changed from the reviewer's, which asked for the store to open within
    // a second. This code cannot read a store without bringing it to the
    // current schema, which needs the write lock, so it waits for the lock
    // instead of failing after five seconds: the reviewer's second remedy.
    assert!(
        opened.is_ok() && took >= Duration::from_secs(5),
        "opening a store to read it, while another connection was writing, gave {opened:?} \
         after {took:?}"
    );
}
