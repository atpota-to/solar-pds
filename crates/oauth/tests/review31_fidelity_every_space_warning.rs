//! An app that asks for every type of space of every account is warned of on
//! the page, also where it names the key the spaces are to have. A key narrows
//! the leave by next to nothing: a type with one space for each account calls
//! it `self`, and so nearly every such space of every app is meant.
//!
//! Proposal 0016 asks for "a prominent warning" for a scope with a wildcard
//! for both the authority and the type, and the reference's page gives it
//! whatever the key.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_oauth::scope::Scope;
use solarpds_oauth::scope::words::describe;

/// Whether the page warns of an app that asks for this alone, and under which
/// headings it puts it.
fn warned(scope: &str) -> (bool, Vec<&'static str>) {
    let read = Scope::parse(scope);
    assert!(matches!(read, Scope::Space(_)), "{scope} is not read");
    let groups = describe(&[read], None);
    assert!(!groups.is_empty(), "nothing is said of {scope}");
    (
        groups.iter().any(|group| group.grave),
        groups.iter().map(|group| group.heading).collect(),
    )
}

#[test]
fn every_type_of_every_account_is_warned_of_whatever_the_key() {
    // What there is a warning for as it is.
    let (grave, headings) = warned("space:*?authority=*");
    assert!(grave, "{headings:?}");
    let quiet: Vec<_> = [
        "space:*?authority=*&skey=self",
        "space:*?authority=*&skey=self&action=read",
        "space:*?authority=*&skey=main&collection=*",
    ]
    .into_iter()
    .map(|scope| (scope, warned(scope)))
    .filter(|(_, (grave, _))| !grave)
    .collect();
    assert!(quiet.is_empty(), "no warning for {quiet:#?}");
}
