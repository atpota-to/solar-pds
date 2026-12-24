//! Somebody is taken out of a space's writers, and writes in it again while the space
//! is on its way to another server: after that has copied it, and before its keeper is
//! active there. The old server is told, and lets them in. Whoever has been heard says
//! nothing twice, so the new server has to ask them. All the servers are real ones, and
//! what `move-in` does with the space is done to their stores.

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
use solarpds_space::meta;
use solarpds_store::space::{CameFrom, Hosted};
use solarpds_syntax::{Did, SpaceRef};
use space_support::oauth::{Client, now};
use space_support::{Person, Server, World, add, by_members, start};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// Within which somebody who is asked at all has been: one after another they are asked
/// as soon as the keeper is active.
const SOON: Duration = Duration::from_secs(10);

fn hosted(server: &Server, space: &str) -> Hosted {
    let found = server.store().hosted_space(SpaceRef::new(space).unwrap());
    found.unwrap().unwrap()
}

/// Who is on a space's list of writers at a server.
fn writers(server: &Server, space: &str) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    server
        .store()
        .space_writers(&hosted(server, space), None, &mut |writer| {
            if !writer.removed {
                all.insert(writer.did);
            }
            true
        })
        .unwrap();
    all
}

/// Waits until these and nobody else are on it.
#[track_caller]
fn has(server: &Server, space: &str, who: &[&Person], what: &str) {
    let who: BTreeSet<String> = who.iter().map(|who| who.did.clone()).collect();
    let began = Instant::now();
    while writers(server, space) != who && began.elapsed() < SOON {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(writers(server, space), who, "{what}, at {}", server.host);
}

/// The same archive without who was taken out, as the reference gives it.
fn without_taken_out(archive: &[u8], space: &str) -> Vec<u8> {
    let mut reader = meta::Reader::new();
    reader.feed(archive);
    let mut out = Vec::new();
    while let Some(entry) = reader.next().unwrap() {
        match entry {
            meta::Entry::Policy(policy) => {
                meta::head(SpaceRef::new(space).unwrap(), &policy, &mut out);
            }
            meta::Entry::Member { did, member } => {
                meta::member(Did::new(&did).unwrap(), member, &mut out);
            }
            meta::Entry::Writer(writer) => meta::writer(&writer, &mut out),
            meta::Entry::End => meta::end(&mut out),
            meta::Entry::Space(_) | meta::Entry::TakenOut { .. } => {}
        }
    }
    out
}

/// Ben and Sam are taken out at Ann's old server, and Ben writes again when the new one
/// has its copy. They live at a third server, or `at_hers`.
///
/// `says` is whether the copy says who was taken out. If it does, Sam stays out. If it
/// does not, all that is known is when the copy was made, and the clock where he lives
/// may be five minutes behind: what he wrote just before the copy passes for later.
fn writes_after_the_copy(at_hers: bool, says: bool) {
    let what = format!("at her server: {at_hers}, said: {says}");
    let world = World::new();
    let ann = Person::new("ann", "old.test");
    let host = if at_hers { "old.test" } else { "third.test" };
    let (ben, sam) = (Person::new("ben", host), Person::new("sam", host));
    let (old, third);
    if at_hers {
        old = start(&world, "old.test", &[&ann, &ben, &sam]);
        third = None;
    } else {
        old = start(&world, "old.test", &[&ann]);
        third = Some(start(&world, "third.test", &[&ben, &sam]));
    }
    let theirs = third.as_ref().unwrap_or(&old);
    // Her account is at the new server too, and not active there.
    let new = start(&world, "new.test", &[]);
    let there = Person::new("ann", "new.test");
    add(&new.store(), &there);
    new.deactivate(&there);

    let space = ann.space("room");
    let members = [(&ben, true, true), (&sam, true, true)];
    old.keep_space(&ann, &space, &by_members(false, false), &members);
    let (one, two) = (Client::public(1), Client::public(2));
    let bens = Own::of(theirs, &ben, &one, &space);
    let sams = Own::of(theirs, &sam, &two, &space);
    bens.put("one", "a rude word");
    sams.put("one", "another");
    has(&old, &space, &[&ben, &sam], &what);
    for who in [&ben, &sam] {
        let who = Did::new(&who.did).unwrap();
        let at = now() * 1_000_000;
        let step = old
            .store()
            .space_writer_remove(&hosted(&old, &space), who, at);
        assert!(step.unwrap().is_some());
    }

    // The last copy of the move, and then he writes again.
    let named = SpaceRef::new(&space).unwrap();
    let at = now() * 1_000_000;
    let since = new.store().space_copy_since(named, at).unwrap();
    let mut copy = Vec::new();
    old.store()
        .space_meta_export(&hosted(&old, &space), &mut copy)
        .unwrap();
    if !says {
        copy = without_taken_out(&copy, &space);
    }
    let from = CameFrom {
        server: "https://old.test",
        repo_follows: false,
        since: Some(since),
        listed: None,
    };
    new.store()
        .space_meta_import_from(&new.account(&there), named, &mut &copy[..], from, at)
        .unwrap();
    assert_eq!(writers(&new, &space), BTreeSet::new(), "{what}");
    bens.put("two", "sorry");
    has(&old, &space, &[&ben], &what);

    there.publish(&world);
    new.store().activate(&there.did, now() * 1_000_000).unwrap();
    old.deactivate(&ann);
    let back: &[&Person] = if says { &[&ben] } else { &[&ben, &sam] };
    has(&new, &space, back, &what);
    // Both have been asked by then, and nobody else comes of it.
    std::thread::sleep(Duration::from_millis(500));
    has(&new, &space, back, &what);
}

#[test]
fn who_writes_again_at_a_third_server_after_the_copy_is_asked_by_the_new_one() {
    writes_after_the_copy(false, false);
    writes_after_the_copy(false, true);
}

#[test]
fn who_writes_again_at_the_old_server_after_the_copy_is_asked_by_the_new_one() {
    writes_after_the_copy(true, false);
    writes_after_the_copy(true, true);
}
