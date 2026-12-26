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
use solarpds_store::{Power, PowerState, Store};

const DID: &str = "did:plc:pppppppppppppppppppppppp";
const NOW: u64 = 1_800_000_000_000_000;

#[test]
fn a_store_never_told_is_awake() {
    let dir = TempDir::new("power-default");
    let store = Store::open(&dir.file("s.db")).unwrap();
    assert_eq!(
        store.power().unwrap(),
        Power {
            state: PowerState::Awake,
            battery: None,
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
    store.set_battery(64).unwrap();
    let power = store.power().unwrap();
    assert_eq!((power.state, power.battery), (PowerState::Awake, Some(64)));
    // A state keeps the charge; a charge keeps the state.
    store
        .set_power(PowerState::WindingDown, Some(7200), NOW)
        .unwrap();
    store.set_battery(14).unwrap();
    let power = store.power().unwrap();
    assert_eq!(
        power,
        Power {
            state: PowerState::WindingDown,
            battery: Some(14),
            retry_after: Some(7200),
            since_micros: NOW,
            // Set by this process, so in this boot, where the kernel names
            // its boots.
            set_this_boot: std::path::Path::new("/proc/sys/kernel/random/boot_id").exists(),
        }
    );
    assert!(!power.state.writes_open());
    // Kept across opening the store again.
    drop(store);
    let again = Store::open_existing(&dir.file("s.db")).unwrap();
    assert_eq!(again.power().unwrap().state, PowerState::WindingDown);
    again.set_power(PowerState::Waking, None, NOW + 1).unwrap();
    assert!(!again.power().unwrap().state.writes_open());
    again.set_power(PowerState::Thrifty, None, NOW + 2).unwrap();
    assert!(again.power().unwrap().state.writes_open());
    // A charge past full is kept as full.
    again.set_battery(250).unwrap();
    assert_eq!(again.power().unwrap().battery, Some(100));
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
    store.set_battery(50).unwrap();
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
