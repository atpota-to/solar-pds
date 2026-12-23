//! Word of a write in the space of somebody who is on the way in or out. The
//! servers are real ones, and what `move-in` and `move-out` leave in the store
//! half way is put there: an account that is not active, and is the host of
//! its spaces.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "space_support/home.rs"]
mod home;
mod space_support;

use home::Own;
use serde_json::json;
use solarpds_store::space::Owed;
use space_support::oauth::Client;
use space_support::{Person, World, by_members, start};
use std::time::{Duration, Instant};

/// The method that a space's host is told with.
const TOLD: &str = "xrpc/com.atproto.space.notifyRepoUpdate";

/// How soon a host is told that is told at all: it is tried at once.
const AT_ONCE: Duration = Duration::from_secs(5);

/// Waits for so many to have been told at an address, for as long as that
/// may take, and says how many were.
fn told(world: &World, at: &str, times: usize) -> usize {
    let began = Instant::now();
    while world.count_asked(at) < times && began.elapsed() < AT_ONCE {
        std::thread::sleep(Duration::from_millis(20));
    }
    world.count_asked(at)
}

#[test]
fn a_neighbour_of_someone_half_moved_in_is_heard_where_they_still_live() {
    let world = World::new();
    let (ann, ben) = (
        Person::new("ann", "home.test"),
        Person::new("ben", "home.test"),
    );
    let home = start(&world, "home.test", &[&ann, &ben]);
    // Ann lives at another server, with her space.
    let mut there = Person::new("ann", "home.test");
    there.host = "old.test".into();
    there.publish(&world);
    home.deactivate(&ann);
    let at = format!("https://old.test/{TOLD}");
    world.put(&at, "");
    let space = ann.space("room");
    let app = Client::public(1);
    let his = Own::of(&home, &ben, &app, &space);
    his.put("one", "before anybody copied anything");
    assert_eq!(told(&world, &at, 1), 1);

    // As the first run of `move-in` leaves it. She lives where she did.
    home.keep_space(
        &ann,
        &space,
        &by_members(false, false),
        &[(&ben, true, true)],
    );
    his.put("two", "after it");
    assert_eq!(
        told(&world, &at, 2),
        2,
        "her server is told nothing more of what he writes"
    );
}

#[test]
fn word_for_a_space_on_its_way_out_is_not_taken_and_then_lost() {
    let world = World::new();
    let (ann, sam) = (
        Person::new("ann", "home.test"),
        Person::new("sam", "sam.test"),
    );
    let home = start(&world, "home.test", &[&ann]);
    let guest = start(&world, "sam.test", &[&sam]);
    ann.publish(&world);
    sam.publish(&world);
    let space = ann.space("room");
    home.keep_space(
        &ann,
        &space,
        &by_members(false, false),
        &[(&sam, true, true)],
    );
    // `move-out` has sent the space, and has yet to let go of it.
    home.deactivate(&ann);
    let app = Client::public(1);
    let his = Own::of(&guest, &sam, &app, &space);
    his.put("one", "hello");
    assert_eq!(told(&world, &format!("https://home.test/{TOLD}"), 1), 1);
    std::thread::sleep(Duration::from_millis(300));

    // It is done, and everybody can know where she is.
    let mut moved = Person::new("ann", "home.test");
    moved.host = "new.test".into();
    moved.publish(&world);
    let at = format!("https://new.test/{TOLD}");
    world.put(&at, "");
    home.store().spaces_left(&home.account(&ann)).unwrap();

    let owed = guest.store().space_owed(10).unwrap();
    let still = owed
        .iter()
        .any(|owed| matches!(owed, Owed::Repo { did, .. } if *did == sam.did));
    assert!(
        still || told(&world, &at, 1) == 1,
        "his server was told that it was taken: {owed:?}, asked: {}",
        json!(world.count_asked(&at))
    );
}
