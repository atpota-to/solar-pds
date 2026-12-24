//! Second review, of the mends up to 8df2cce. When all 64 registrations of a
//! space are live, somebody who is known in it has the place of a stranger. A
//! registration is counted as whoever's made it first, and never as that of
//! whom it has been renewed for since.
//!
//! An app that keeps a copy of a space registers once, with one address and
//! one secret, and renews that with every credential it is given, for whichever
//! of its people it asked with. So one that was first given a credential for
//! somebody who is not on the list, of a space that anybody may read, stays a
//! stranger's when members ask with it, and may give way to the next member who
//! registers.
//!
//! That is left so. A member once took over what they renewed, and it cost them
//! more: what they had looked at once in four apps of others counted as theirs
//! for as long as the others went on, and they were let in with no fifth (see
//! `review33_keys_taken_over.rs`). This holds what is left of the harm: the app is
//! back as soon as it asks with a member again, which it does before its
//! credential ends, and is that member's then and gives way to nobody.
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
/// another. Whether the app is told of what happens after that, and again once
/// it has asked with Carol, and again once Bob has registered two more.
fn is_told_after(name: &str, first: &str) -> [bool; 3] {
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
    let renews = || w.listen(&own, (APP, CAROL), START + HOUR, START).unwrap();
    let is_told = || w.told(&own, START).contains(&APP.to_owned());
    let bob = |n: usize| {
        let at = format!("https://bob{n}.test/");
        w.listen(&own, (&at, BOB), START + HOUR, START).unwrap();
    };
    renews();
    assert!(is_told());
    bob(0);
    let after = is_told();
    renews();
    let again = is_told();
    bob(1);
    bob(2);
    [after, again, is_told()]
}

#[test]
fn what_a_member_has_renewed_gives_way_like_a_strangers_and_is_back_with_the_next_renewal() {
    let told = is_told_after("listeners-renewed-by-member", "did:web:first.test");
    assert_eq!(told, [false, true, true]);
}

/// The control.
#[test]
fn what_a_member_has_made_does_not_give_way() {
    assert_eq!(is_told_after("listeners-made-by-member", CAROL), [true; 3]);
}
