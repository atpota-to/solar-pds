//! Second review, of the mends up to 8df2cce. When all 64 registrations of a
//! space are live, somebody who is known in it has the place of a stranger. A
//! registration is counted as whoever's made it first, and never as that of
//! whom it has been renewed for since.
//!
//! An app that keeps a copy of a space registers once, with one address and
//! one secret, and renews that with every credential it is given, for whichever
//! of its people it asked with. So one that was first given a credential for
//! somebody who is not on the list, of a space that anybody may read, stays a
//! stranger's when members ask with it. It gives way to the next member who
//! registers, and all of its people stop hearing of what is new.
//!
//! The control: one that a member made first does not give way.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;
mod space_world;

use solarpds_store::space::MAX_LISTENERS;
use space_support::{ALICE, BOB, START, uri};
use space_world::{ANYONE, CAROL, HOUR, MINUTE, READS, world};

/// The registration of an app that keeps a copy.
const APP: &str = "https://app.test/";

/// Strangers have all the places but the app's, which was made for `first`
/// and has been renewed for Carol, who is on the list. Then Bob registers
/// another. Whether the app is told of what happens after that.
fn is_told_after(name: &str, first: &str) -> bool {
    let w = world(name);
    let own = uri(ALICE, "own");
    w.create(&own, ANYONE, START);
    w.put_members(&own, &[(CAROL, READS)], START);
    w.listen(&own, (APP, first), START + MINUTE, START).unwrap();
    for n in 1..MAX_LISTENERS {
        // None has more than one, so what ends first gives way.
        let who = format!("did:web:n{n}.test");
        let endpoint = format!("https://n{n}.test/");
        let until = START + 2 * HOUR;
        w.listen(&own, (&endpoint, &who), until, START).unwrap();
    }
    let renewed = START + HOUR;
    w.listen(&own, (APP, CAROL), renewed, START).unwrap();
    assert!(w.told(&own, START).contains(&APP.to_owned()));
    let new = ("https://bob.test/", BOB);
    w.listen(&own, new, START + HOUR, START).unwrap();
    w.told(&own, START).contains(&APP.to_owned())
}

#[test]
fn what_a_member_has_renewed_does_not_give_way_like_a_strangers() {
    assert!(is_told_after(
        "listeners-renewed-by-member",
        "did:web:first.test"
    ));
}

/// The control.
#[test]
fn what_a_member_has_made_does_not_give_way() {
    assert!(is_told_after("listeners-made-by-member", CAROL));
}
