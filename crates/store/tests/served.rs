//! What the store knows for whoever looks at its accounts: what the last server on it went
//! by, and whether somebody else is writing to it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use rusqlite::Connection;
use solarpds_store::{Served, Store};

fn served(host: &str) -> Served {
    Served {
        address: format!("https://{host}"),
        directory: "http://127.0.0.1:1".to_owned(),
    }
}

#[test]
fn what_the_last_server_went_by_is_known_and_written_only_if_it_is_new() {
    let dir = TempDir::new("served");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    assert_eq!(store.served().unwrap(), None);
    store.serve_as(&served("one.test")).unwrap();
    assert_eq!(store.served().unwrap(), Some(served("one.test")));
    // The same again is not written, so it does not wait for anybody who is writing.
    let other = Connection::open(&path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    store.serve_as(&served("one.test")).unwrap();
    other.execute_batch("ROLLBACK").unwrap();
    store.serve_as(&served("two.test")).unwrap();
    drop(store);
    let store = Store::open_existing(&path).unwrap();
    assert_eq!(store.served().unwrap(), Some(served("two.test")));
}

#[test]
fn whether_somebody_else_is_writing_is_known_without_waiting() {
    let dir = TempDir::new("held");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    store.ready_to_write().unwrap();
    let other = Connection::open(&path).unwrap();
    // Reading is no writing.
    other.execute_batch("BEGIN").unwrap();
    other
        .query_row("SELECT count(*) FROM account", [], |_| Ok(()))
        .unwrap();
    store.ready_to_write().unwrap();
    other.execute_batch("COMMIT; BEGIN IMMEDIATE").unwrap();
    let began = std::time::Instant::now();
    assert!(store.ready_to_write().unwrap_err().is_busy());
    assert!(began.elapsed() < std::time::Duration::from_secs(1));
    other.execute_batch("ROLLBACK").unwrap();
    store.ready_to_write().unwrap();
}

#[test]
fn a_write_at_once_does_not_wait_and_the_next_does_again() {
    let dir = TempDir::new("at-once");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let other = Connection::open(&path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = std::time::Instant::now();
    let done = store.at_once(|| store.serve_as(&served("one.test")));
    assert!(done.unwrap().unwrap_err().is_busy());
    assert!(began.elapsed() < std::time::Duration::from_secs(1));
    let lets_go = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        other.execute_batch("ROLLBACK").unwrap();
    });
    store.serve_as(&served("one.test")).unwrap();
    lets_go.join().unwrap();
    assert_eq!(store.served().unwrap(), Some(served("one.test")));
}
