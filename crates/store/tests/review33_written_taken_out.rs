//! Whoever the keeper of a space took out of its writers, and who has not
//! written since, stays out when the space comes here. `docs/spaces.md` says so
//! of whoever was taken out by the time of the copy, and names the two cases in
//! which somebody who was taken out at the old server is back all the same.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_space::meta;
use solarpds_store::Account;
use solarpds_store::space::{CameFrom, Outcome, Owed};
use space_support::{ALICE, BOB, START, account, space, uri};
use space_world::{ANYONE, DAVE, DAY, HOUR, World, did, policy, rev, world};
use std::io::Cursor;

/// A copy of a space that lets anybody write, with Bob in it as he is, who was
/// heard of there at a time.
fn copy(w: &World, uri: &str, heard: u64) -> Vec<u8> {
    let bob = w.store.space_head(&w.bob, space(uri)).unwrap().unwrap();
    let mut out = Vec::new();
    meta::head(space(uri), &policy(ANYONE), &mut out);
    let writer = meta::Writer {
        did: did(BOB),
        repo_rev: bob.rev,
        data: bob.data,
        space_rev: rev(heard),
    };
    meta::writer(&writer, &mut out);
    meta::end(&mut out);
    out
}

/// The server does all that it owes. The one that Alice's account is at takes
/// all that it is told: what it knows already it passes over, and says 200.
fn settled(w: &World, uri: &str, now: u64) {
    for owed in w.owed() {
        if let Owed::Judge { did, rev, data, .. } = &owed {
            let who = space_world::did(did);
            w.store
                .space_wrote(&w.hosted(uri), None, who, *rev, data, now)
                .unwrap();
        }
        w.store.space_outcome(&owed, Outcome::Told, now).unwrap();
    }
    assert_eq!(w.owed(), []);
}

fn dave(w: &World) -> Account {
    account(&w.store, DAVE, true)
}

/// Alice keeps a space here. Bob and then Dave write in it, and she takes Dave
/// out. She leaves without her spaces, has the space at the other server, comes
/// home a month later and says that what is there is to take the place of what
/// is here. Nothing was owed to anybody. The old server does not answer when it
/// is to be looked at again, so that the first copy is the last.
#[test]
fn who_was_taken_out_here_is_not_back_when_the_space_comes_home() {
    let w = world("w-out-here");
    let own = uri(ALICE, "own");
    let dave = dave(&w);
    w.create(&own, ANYONE, START);
    w.write(&w.bob, &own, START + HOUR);
    w.write(&dave, &own, START + 2 * HOUR);
    w.store
        .space_writer_remove(&w.hosted(&own), did(DAVE), START + 3 * HOUR)
        .unwrap()
        .unwrap();
    assert_eq!(w.live(&own), [BOB]);
    w.store.deactivate(ALICE, START + DAY).unwrap();
    assert_eq!(w.owed(), []);

    let now = START + 30 * DAY;
    let since = w.store.space_copy_since(space(&own), now).unwrap();
    assert_eq!(
        since,
        rev(now),
        "nothing was owed when the copy was asked for"
    );
    let there = copy(&w, &own, START + 2 * DAY);
    w.store
        .space_meta_import_from(
            &w.alice,
            space(&own),
            &mut Cursor::new(there),
            CameFrom {
                server: "https://old.example.com",
                repo_follows: false,
                since: Some(since),
                listed: None,
            },
            now + 1,
        )
        .unwrap();
    settled(&w, &own, now + 2);
    w.store.activate(ALICE, now + 3).unwrap();
    settled(&w, &own, now + 4);
    assert_eq!(w.live(&own), [BOB], "Dave has not written since");
}

/// An app moves the space here, which has never been here. Dave had written
/// after Bob, and was taken out at the old server before the app asked for the
/// copy. The app does not say when that was, and the copy does not say that
/// anybody was taken out. The last it knows of is what Bob wrote, so what Dave
/// wrote after that is as if the old server had taken it after the copy. He is
/// out for good once he is taken out here.
#[test]
fn who_was_taken_out_there_is_back_when_an_app_brings_the_space_until_taken_out_here() {
    let w = world("w-out-app");
    let own = uri(ALICE, "own");
    let dave = dave(&w);
    w.store.deactivate(ALICE, START).unwrap();
    w.write(&w.bob, &own, START + HOUR);
    w.write(&dave, &own, START + 2 * HOUR);
    settled(&w, &own, START + 2 * HOUR + 1);

    let there = copy(&w, &own, START + HOUR + 1);
    let now = START + DAY;
    w.store
        .space_meta_import(&w.alice, space(&own), &mut Cursor::new(there), now)
        .unwrap();
    w.store.activate(ALICE, now + 1).unwrap();
    settled(&w, &own, now + 2);
    assert_eq!(w.live(&own), [BOB, DAVE]);
    w.store
        .space_writer_remove(&w.hosted(&own), did(DAVE), now + 3)
        .unwrap()
        .unwrap();
    w.store.deactivate(ALICE, now + 4).unwrap();
    w.store.activate(ALICE, now + 5).unwrap();
    settled(&w, &own, now + 6);
    assert_eq!(w.live(&own), [BOB], "Dave has not written since");
}
