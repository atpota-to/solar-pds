//! Review of the last mends: what `Store::writable` leaves behind of the write it begins.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::TempDir;
use solarpds_store::{PowerState, Store};
use std::time::{Duration, Instant};

fn free(path: &std::path::Path) {
    let other = rusqlite::Connection::open(path).unwrap();
    other.busy_timeout(Duration::ZERO).unwrap();
    other.execute_batch("BEGIN IMMEDIATE; ROLLBACK").unwrap();
}

/// A store as a power cut leaves it, writes closed or not: the store's file, its log and
/// nothing else. Nothing of either changes, and no lock and no transaction is left.
#[test]
fn it_writes_nothing_and_holds_nothing() {
    for state in [PowerState::Awake, PowerState::Waking, PowerState::Asleep] {
        let dir = TempDir::new(&format!("review42-last-{}", state.name()));
        let path = dir.file("s.db");
        let live = Store::open(&path).unwrap();
        live.checkpoint().unwrap();
        live.set_power(state, None, 1_700_000_000_000_000).unwrap();
        let cut = dir.file("cut.db");
        std::fs::copy(&path, &cut).unwrap();
        std::fs::copy(dir.file("s.db-wal"), dir.file("cut.db-wal")).unwrap();
        assert!(std::fs::metadata(dir.file("cut.db-wal")).unwrap().len() > 0);

        let store = Store::open_existing(&cut).unwrap();
        let read =
            || ["cut.db", "cut.db-wal", "cut.db-shm"].map(|f| std::fs::read(dir.file(f)).unwrap());
        let before = read();
        let version = store.data_version().unwrap();
        let store = store.writable().unwrap();
        assert_eq!(store.data_version().unwrap(), version);
        assert!(read() == before, "something was written");
        free(&cut);
        assert_eq!(store.power().unwrap().state, state);

        // It waits for the lock as before.
        let other = rusqlite::Connection::open(&cut).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let ends = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            other.execute_batch("ROLLBACK").unwrap();
        });
        let began = Instant::now();
        store
            .set_power(PowerState::Awake, None, 1_700_000_000_000_001)
            .unwrap();
        assert!(began.elapsed() > Duration::from_millis(1000));
        ends.join().unwrap();
    }
}

/// While another writes, reads or is at a checkpoint, it is as if nobody had looked: a
/// write after it is in no transaction, and others see it.
#[test]
fn beside_a_writer_no_transaction_is_left_open() {
    let dir = TempDir::new("review42-last-beside");
    let path = dir.file("s.db");
    drop(Store::open(&path).unwrap());
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let store = Store::open_existing(&path).unwrap().writable().unwrap();
    other.execute_batch("ROLLBACK").unwrap();
    store
        .set_power(PowerState::Asleep, None, 1_700_000_000_000_000)
        .unwrap();
    let seen = Store::open_existing(&path).unwrap();
    assert_eq!(seen.power().unwrap().state, PowerState::Asleep);
    free(&path);
    store.checkpoint().unwrap();
}
