//! A space that is live here gets another set of writers from the server that its
//! keeper comes home from. A neighbour who was in the one that goes is told of to
//! that server again, which may take it after it gave the copy. They are in the
//! space when it is here, and whoever was taken out here is not.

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
use solarpds_store::space::{CameFrom, Outcome, Owed};
use space_support::{ALICE, BOB, START, account, space, uri};
use space_world::{ANYONE, DAVE, DAY, HOUR, did, policy, world};
use std::io::Cursor;

/// Who is in the space at the end if the other server was looked at so often.
fn known_after(looks: u64) -> Vec<String> {
    let w = world(&format!("j-known-again-{looks}"));
    let own = uri(ALICE, "own");
    let dave = account(&w.store, DAVE, true);
    w.create(&own, ANYONE, START);
    w.write(&w.bob, &own, START + HOUR);
    w.write(&dave, &own, START + 2 * HOUR);
    w.store
        .space_writer_remove(&w.hosted(&own), did(DAVE), START + 3 * HOUR)
        .unwrap()
        .unwrap();
    w.store.deactivate(ALICE, START + DAY).unwrap();

    // The other server has the space, and nobody in it.
    let mut there = Vec::new();
    meta::head(space(&own), &policy(ANYONE), &mut there);
    meta::end(&mut there);
    let now = START + 30 * DAY;
    for look in 0..looks {
        let since = w.store.space_copy_since(space(&own), now + look).unwrap();
        w.store
            .space_meta_import_from(
                &w.alice,
                space(&own),
                &mut Cursor::new(there.clone()),
                CameFrom {
                    server: "https://old.example.com",
                    repo_follows: false,
                    since: Some(since),
                    listed: None,
                },
                now + look,
            )
            .unwrap();
    }
    // It takes what it is told a moment later, and is not looked at again.
    let owed = w.owed();
    assert!(matches!(&owed[..], [Owed::Repo { did, .. }] if did == BOB));
    w.store
        .space_outcome(&owed[0], Outcome::Told, now + 3)
        .unwrap();
    w.store.activate(ALICE, now + 4).unwrap();
    for owed in w.owed() {
        let Owed::Judge { did, rev, data, .. } = &owed else {
            panic!("{owed:?}");
        };
        let who = space_world::did(did);
        w.store
            .space_wrote(&w.hosted(&own), None, who, *rev, data, now + 5)
            .unwrap();
        w.store
            .space_outcome(&owed, Outcome::Told, now + 5)
            .unwrap();
    }
    w.live(&own)
}

/// It is looked at twice by a move, or once if it does not answer the second time.
#[test]
fn a_neighbour_the_old_server_took_after_the_copy_is_here_and_who_was_taken_out_is_not() {
    assert_eq!(
        (known_after(1), known_after(2)),
        (vec![BOB.into()], vec![BOB.into()])
    );
}
