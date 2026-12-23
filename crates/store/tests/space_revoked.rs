//! Credentials that an authority elsewhere has taken back: which are kept, for
//! how long, and how many.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_store::space::{Bound, MAX_REVOKED, SpaceError};
use solarpds_store::{Error, PowerState};
use space_support::{FAR, START, uri};
use space_world::{MINUTE, World, world};

fn revoked(w: &World, space: &str, jti: &str) -> bool {
    w.store.space_is_revoked(space, jti).unwrap()
}

fn too_many(result: &Result<(), SpaceError>) -> bool {
    matches!(result, Err(SpaceError::TooMany(Bound::Revoked)))
}

#[test]
fn a_credential_that_was_taken_back_is_known_by_its_space_and_its_id() {
    let w = world("revoked-known");
    let (one, two) = (uri(FAR, "one"), uri(FAR, "two"));
    // Nothing is kept for a space that nobody here writes in, and no table is
    // made for it.
    w.store.space_revoke(&one, &["a"], START).unwrap();
    assert!(!revoked(&w, &one, "a"));
    w.write(&w.bob, &two, START);
    w.store.space_revoke(&one, &["a"], START).unwrap();
    assert_eq!(w.count("space_revoked"), 0);

    w.write(&w.bob, &one, START);
    let long = "x".repeat(10_000);
    w.store
        .space_revoke(&one, &["a", &long, "a"], START)
        .unwrap();
    assert!(revoked(&w, &one, "a") && revoked(&w, &one, &long));
    assert!(!revoked(&w, &one, "b") && !revoked(&w, &two, "a"));
    assert_eq!(w.count("space_revoked"), 2);
    let longest: i64 = w
        .conn
        .query_row("SELECT max(length(jti)) FROM space_revoked", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(longest, 16);
    let w = w.restart();
    assert!(revoked(&w, &one, "a"));
}

#[test]
fn one_is_kept_for_longer_than_it_could_have_lasted_and_goes_after_that() {
    let w = world("revoked-lapse");
    let (one, two) = (uri(FAR, "one"), uri(FAR, "two"));
    w.write(&w.bob, &one, START);
    w.write(&w.bob, &two, START);
    w.store.space_revoke(&one, &["a", "b"], START).unwrap();
    // Said again it is kept for as long again.
    w.store
        .space_revoke(&one, &["b"], START + 10 * MINUTE)
        .unwrap();
    // What has ended goes with the next that comes, of whatever space.
    let end = START + 65 * MINUTE;
    w.store.space_revoke(&two, &["c"], end - 1).unwrap();
    assert!(revoked(&w, &one, "a"));
    w.store.space_revoke(&two, &["d"], end).unwrap();
    assert!(!revoked(&w, &one, "a"));
    assert!(revoked(&w, &one, "b"));
    assert_eq!(w.count("space_revoked"), 3);
}

#[test]
fn a_space_has_a_thousand_at_once_and_more_are_refused_whole() {
    let w = world("revoked-many");
    let (one, two) = (uri(FAR, "one"), uri(FAR, "two"));
    w.write(&w.bob, &one, START);
    w.write(&w.bob, &two, START);
    let names: Vec<String> = (0..=MAX_REVOKED).map(|n| format!("j{n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    assert!(too_many(&w.store.space_revoke(&one, &names, START)));
    w.store
        .space_revoke(&one, &names[..MAX_REVOKED - 1], START)
        .unwrap();
    assert!(too_many(&w.store.space_revoke(&one, &["x", "y"], START)));
    assert!(!revoked(&w, &one, "x"));
    w.store.space_revoke(&one, &["x"], START).unwrap();
    // One that is there already takes no place, and another space has its own.
    w.store.space_revoke(&one, &["j0"], START).unwrap();
    w.store.space_revoke(&two, &["y"], START).unwrap();
    assert!(too_many(&w.store.space_revoke(&one, &["y"], START)));
    w.store
        .space_revoke(&one, &["y"], START + 65 * MINUTE)
        .unwrap();
}

/// It counts at once, and whoever sent it says it again, since it would be
/// forgotten if the server stopped.
#[test]
fn while_writes_are_closed_it_counts_and_is_not_said_to_be_kept() {
    let w = world("revoked-closed");
    let one = uri(FAR, "one");
    w.write(&w.bob, &one, START);
    w.power(PowerState::Asleep);
    let closed = |jtis: &[&str], now: u64| {
        let result = w.store.space_revoke(&one, jtis, now);
        match result {
            Err(SpaceError::Store(Error::WritesClosed)) => true,
            Err(SpaceError::TooMany(Bound::Revoked)) => false,
            other => panic!("{other:?}"),
        }
    };
    assert!(closed(&["a"], START));
    assert!(revoked(&w, &one, "a") && !revoked(&w, &uri(FAR, "two"), "a"));
    assert_eq!(w.count("space_revoked"), 0);
    // There is an end to it here too.
    let names: Vec<String> = (0..MAX_REVOKED).map(|n| format!("j{n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    assert!(!closed(&names, START));
    assert!(!revoked(&w, &one, "j0"));
    assert!(closed(&names[1..], START));
    assert!(closed(&names[1..], START + 1));
    assert!(!closed(&["b"], START + 1));
    assert!(closed(&["b"], START + 1 + 65 * MINUTE));

    w.power(PowerState::Awake);
    assert!(revoked(&w, &one, "b"));
    w.store
        .space_revoke(&one, &["b"], START + 66 * MINUTE)
        .unwrap();
    let w = w.restart();
    assert!(revoked(&w, &one, "b"));
}
