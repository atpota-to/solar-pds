//! A service that renewed what it asked for is not told that it has lapsed,
//! whatever became of word that the space was deleted: the mend that let a
//! member take over a service, and the one that writes down what came of telling
//! it, both went by what is remembered of its row.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_store::space::Outcome;
use space_support::{ALICE, START, uri};
use space_world::{ANYONE, CAROL, HOUR, MINUTE, World, world};

/// Who is told an hour and a bit after they first asked, having renewed for
/// longer than that, if the space is deleted and made again in between, and
/// telling of that fails first so many times.
fn told_after(failures: u32) -> Vec<String> {
    let w: World = world(&format!("between-renewal-{failures}"));
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    let service = ("https://a.test/", CAROL);
    w.listen(&own, service, START + HOUR, START).unwrap();
    let renewed = START + 50 * MINUTE;
    w.listen(&own, service, renewed + HOUR, renewed).unwrap();

    let deleted = renewed + MINUTE;
    w.store.space_delete(&w.hosted(&own), deleted).unwrap();
    for n in 0..failures {
        let owed = w.owed();
        assert_eq!(owed.len(), 1, "{owed:?}");
        let now = deleted + 1 + u64::from(n);
        w.store
            .space_outcome(&owed[0], Outcome::Again, now)
            .unwrap();
    }
    w.create(&own, ANYONE, deleted + MINUTE);
    w.told(&own, START + HOUR + 1)
}

#[test]
fn a_renewal_outlives_word_of_a_deletion_that_did_not_come_through() {
    assert_eq!(told_after(0), ["https://a.test/"]);
    assert_eq!(told_after(1), ["https://a.test/"]);
}
