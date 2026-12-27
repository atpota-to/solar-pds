//! Who is asked, after a start, whether they wrote in a space meanwhile. To be
//! asked is to be told that one is on the list, and which list: so nobody is
//! who may not write there, or whose space is gone or not kept here now.

use super::caller::tests::{Here, start};
use crate::oauth_support::now;
use crate::space_support::{Person, World, by_members};
use solarpds_space::Member;
use solarpds_store::space::Hosted;
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::collections::BTreeSet;

/// Has somebody's account here be one that is not active.
fn is_away(here: &Here, who: &Person) {
    let db = rusqlite::Connection::open(&here.server.path).unwrap();
    let changed = db
        .execute(
            "UPDATE account SET status = 'deactivated' WHERE did = ?1",
            [&who.did],
        )
        .unwrap();
    assert_eq!(changed, 1);
}

/// Wherever in the lists it is begun, only those are found who may write in a
/// space that is here, and have not been heard of, or not since they were taken
/// out of the writers: not who may only read, not who was taken off the list, not
/// who wrote, not somebody whose account is active here, and nobody of a space that
/// was deleted or whose authority is not active. Each who should be is found.
#[test]
fn only_those_are_asked_who_may_write_and_are_not_heard_of() {
    let world = World::new();
    let [ann, eve, mia] = ["ann", "eve", "mia"].map(|name| Person::new(name, "home.test"));
    let here = start(&world, "home.test", &[&ann, &eve, &mia]);
    let away = |name: &str| Person::new(name, "away.test");
    let (reads, off, wrote, out) = (away("reads"), away("off"), away("wrote"), away("out"));
    let both = [away("one"), away("two"), away("three")];
    let policy = by_members(false, false);
    let mut listed = vec![
        (&reads, true, false),
        (&off, true, true),
        (&wrote, true, true),
        (&out, true, true),
        (&mia, true, true),
    ];
    listed.extend(both.iter().map(|who| (who, true, true)));
    let spaces = [
        ann.space("room"),
        ann.space("gone"),
        eve.space("asleep"),
        ann.space("other"),
    ];
    for (space, keeper) in spaces.iter().zip([&ann, &ann, &eve, &ann]) {
        here.server.keep_space(keeper, space, &policy, &listed);
    }
    let store = here.server.store();
    let micros = || now() * 1_000_000;
    let hosted = |space: &str| -> Hosted {
        let space = SpaceRef::new(space).unwrap();
        store.hosted_space(space).unwrap().unwrap()
    };
    fn did(who: &Person) -> Did<'_> {
        Did::new(&who.did).unwrap()
    }
    for space in &spaces {
        let space = hosted(space);
        for who in [&wrote, &out] {
            let rev = Tid::from_parts(micros() - 1_000_000, 1).unwrap();
            store
                .space_wrote(&space, None, did(who), rev, &[1; 32], micros())
                .unwrap();
        }
        store
            .space_writer_remove(&space, did(&out), micros())
            .unwrap();
        store
            .space_members_remove(&space, &[did(&off)], micros())
            .unwrap();
    }
    store.space_delete(&hosted(&spaces[1]), micros()).unwrap();
    is_away(&here, &eve);
    let wanted: BTreeSet<(String, String)> = [&spaces[0], &spaces[3]]
        .into_iter()
        .flat_map(|space| {
            let all = both.iter().chain([&out]);
            all.map(|who| (space.clone(), who.did.clone()))
        })
        .collect();
    for luck in (0..200_u64).map(|n| n.wrapping_mul(0x9e37_79b9_7f4a_7c15)) {
        let found = store.space_members_unheard(luck, 64).unwrap();
        let pairs: Vec<_> = found
            .iter()
            .map(|one| (one.space.clone(), one.did.clone()))
            .collect();
        assert_eq!(pairs.len(), wanted.len(), "{luck}: {pairs:?}");
        assert_eq!(pairs.into_iter().collect::<BTreeSet<_>>(), wanted, "{luck}");
        // With room for a few only, no one of them comes twice.
        let few = store.space_members_unheard(luck, 4).unwrap();
        let few: BTreeSet<_> = few.into_iter().map(|one| (one.space, one.did)).collect();
        assert_eq!(few.len(), 4);
        assert!(few.is_subset(&wanted));
    }
    // Mia lives here. Once she has moved out she is somebody of elsewhere.
    is_away(&here, &mia);
    let found = store.space_members_unheard(7, 64).unwrap();
    assert_eq!(found.iter().filter(|one| one.did == mia.did).count(), 2);
    assert_eq!(found.len(), wanted.len() + 2);
    // Somebody who may write no more is not asked.
    let nothing = Member {
        read: true,
        write: false,
    };
    store
        .space_members_put(&hosted(&spaces[0]), &[(did(&both[0]), nothing)], micros())
        .unwrap();
    let found = store.space_members_unheard(7, 64).unwrap();
    assert_eq!(found.len(), wanted.len() + 1);
}
