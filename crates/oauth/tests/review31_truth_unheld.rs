//! What no other test holds of the scopes for spaces: each of these passes,
//! and fails if the one line it is about is taken out.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_oauth::scope::Scope;

/// The page on which people see what their apps can do leaves out what gives
/// nothing. An app that may end a space, and may write to no collection, can do
/// something; one that may only write, and to no collection, cannot.
#[test]
fn whether_a_scope_gives_anything_counts_what_may_be_done_with_the_space() {
    let gives = |scope: &str| match Scope::parse(scope) {
        Scope::Space(space) => space.gives(),
        other => panic!("{scope}: {other:?}"),
    };
    let kind = "space:com.example.group";
    for (more, want) in [
        ("?action=create", false),
        ("?action=create&action=delete", false),
        ("?action=create&manage=delete", true),
        ("?collection=com.example.note&action=create", true),
        ("?action=read", true),
        ("?action=read_self", true),
    ] {
        assert_eq!(gives(&format!("{kind}{more}")), want, "{more}");
    }
}
