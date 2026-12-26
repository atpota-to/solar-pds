//! The power state the store keeps for the box's supervisor, and what the
//! wake checklist asks of the store.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::readings::Reading;
use solarpds_store::{BlobAdded, Power, PowerState, Store};

const DID: &str = "did:plc:pppppppppppppppppppppppp";
const NOW: u64 = 1_800_000_000_000_000;

/// Keeps a charge as it is read.
fn read(store: &Store, percent: u8) {
    let reading = Reading {
        battery: Some(percent),
        ..Reading::default()
    };
    store.keep_reading(&reading, NOW).unwrap();
}

/// The charge as it was last read.
fn charge(store: &Store) -> Option<u8> {
    store
        .last_reading()
        .unwrap()
        .and_then(|last| last.reading.battery)
}

#[test]
fn a_store_never_told_is_awake() {
    let dir = TempDir::new("power-default");
    let store = Store::open(&dir.file("s.db")).unwrap();
    assert_eq!(
        store.power().unwrap(),
        Power {
            state: PowerState::Awake,
            retry_after: None,
            since_micros: 0,
            set_this_boot: false,
        }
    );
    assert!(store.power().unwrap().state.writes_open());
}

#[test]
fn the_state_and_the_battery_are_kept_apart() {
    let dir = TempDir::new("power-kept");
    let store = Store::open(&dir.file("s.db")).unwrap();
    // A reading before any state: awake, with the charge.
    read(&store, 64);
    assert_eq!(store.power().unwrap().state, PowerState::Awake);
    assert_eq!(charge(&store), Some(64));
    // A state keeps the charge; a charge keeps the state.
    store
        .set_power(PowerState::WindingDown, Some(7200), NOW)
        .unwrap();
    read(&store, 14);
    let power = store.power().unwrap();
    assert_eq!(
        power,
        Power {
            state: PowerState::WindingDown,
            retry_after: Some(7200),
            since_micros: NOW,
            // Set by this process, so in this boot, where the kernel names
            // its boots.
            set_this_boot: std::path::Path::new("/proc/sys/kernel/random/boot_id").exists(),
        }
    );
    assert!(!power.state.writes_open());
    assert_eq!(charge(&store), Some(14));
    // Kept across opening the store again.
    drop(store);
    let again = Store::open_existing(&dir.file("s.db")).unwrap();
    assert_eq!(again.power().unwrap().state, PowerState::WindingDown);
    again.set_power(PowerState::Waking, None, NOW + 1).unwrap();
    assert!(!again.power().unwrap().state.writes_open());
    again.set_power(PowerState::Thrifty, None, NOW + 2).unwrap();
    assert!(again.power().unwrap().state.writes_open());
    // A charge past full is kept as full.
    read(&again, 250);
    assert_eq!(charge(&again), Some(100));
}

#[test]
fn a_state_that_is_set_again_has_been_so_since_the_first_time() {
    let dir = TempDir::new("power-since");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let set = |state, now| {
        store.set_power(state, None, NOW + now).unwrap();
        store.power().unwrap().since_micros
    };
    // A reading makes the row, and says nothing of since when.
    read(&store, 50);
    assert_eq!(store.power().unwrap().since_micros, 0);
    assert_eq!(set(PowerState::Awake, 1), NOW + 1);
    assert_eq!(set(PowerState::Awake, 2), NOW + 1);
    assert_eq!(set(PowerState::Thrifty, 3), NOW + 3);
    assert_eq!(set(PowerState::Thrifty, 4), NOW + 3);
    // What closes writes is told from the one before by this, so it moves each time.
    for (state, now) in [
        (PowerState::WindingDown, 5),
        (PowerState::WindingDown, 6),
        (PowerState::Asleep, 7),
        (PowerState::Asleep, 8),
        (PowerState::Waking, 9),
        (PowerState::Waking, 10),
        (PowerState::Awake, 11),
    ] {
        assert_eq!(set(state, now), NOW + now, "{}", state.name());
    }
    // The clock was ahead, and has been put right.
    assert_eq!(set(PowerState::Awake, 8), NOW + 8);
    // Set again all the same: the wait that went with it is what was said last.
    store
        .set_power(PowerState::Awake, Some(60), NOW + 12)
        .unwrap();
    let power = store.power().unwrap();
    assert_eq!((power.retry_after, power.since_micros), (Some(60), NOW + 8));
}

/// What runs every few minutes does not look through all the files that there are.
#[test]
fn a_store_that_is_opened_untidied_keeps_what_the_next_one_clears() {
    let dir = TempDir::new("power-untidied");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[9; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    // Taken in at the beginning of 1970, and no record refers to it.
    let added = store
        .upload_blob(&account, &mut [7u8; 64].as_slice(), "image/png", 1)
        .unwrap();
    let (BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) = added;
    drop(store);
    let blobs = dir.file("s.db.blobs").join(DID);
    let left = [
        blobs.join(info.cid.to_string()),
        blobs.join(".incoming-4294967295-1"),
        dir.file("s.db.import-4294967295-1"),
    ];
    for scratch in &left[1..] {
        std::fs::write(scratch, b"cut short").unwrap();
    }
    let there = || left.each_ref().map(|file| file.exists());

    let store = Store::open_untidied(&path).unwrap();
    assert_eq!(there(), [true; 3]);
    read(&store, 64);
    assert_eq!(charge(&store), Some(64));
    assert!(store.account(DID).unwrap().is_some());
    drop(store);
    assert_eq!(there(), [true; 3]);
    // Uploads are kept in a store that `wake` has not opened since the machine was
    // started, as the row says that the reading made. One that was never told has none.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute("DELETE FROM power", []).unwrap();
    drop(conn);
    drop(Store::open_existing(&path).unwrap());
    assert_eq!(there(), [false; 3]);

    // It is a store, or it is not opened, and none is made.
    let none = dir.file("none.db");
    assert!(Store::open_untidied(&none).is_err());
    assert!(!none.exists());
    std::fs::write(&none, b"a letter to somebody").unwrap();
    assert!(Store::open_untidied(&none).is_err());
}

#[test]
fn names_go_both_ways() {
    for state in [
        PowerState::Awake,
        PowerState::Thrifty,
        PowerState::WindingDown,
        PowerState::Waking,
        PowerState::Asleep,
    ] {
        assert_eq!(PowerState::parse(state.name()), Some(state));
    }
    assert_eq!(PowerState::parse("napping"), None);
    assert!(!PowerState::Asleep.writes_open());
}

#[test]
fn what_the_wake_checklist_asks() {
    let dir = TempDir::new("power-checklist");
    let store = Store::open(&dir.file("s.db")).unwrap();
    assert_eq!(store.newest_revision_micros().unwrap(), None);
    let key = SigningKey::from_bytes(Curve::K256, &[9; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let newest = store.newest_revision_micros().unwrap().unwrap();
    // The account's first commit is made at NOW, give or take the
    // microseconds a revision may be moved on by.
    assert!((NOW..NOW + 1_000).contains(&newest), "{newest}");
    assert_eq!(store.quick_check().unwrap(), None);
    store.checkpoint().unwrap();
    // Nothing is lost by it.
    assert!(store.account(DID).unwrap().is_some());
}
