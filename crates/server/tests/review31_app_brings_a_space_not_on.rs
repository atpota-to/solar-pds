//! What the server refuses an account whose spaces are not on, an app can do
//! with an archive all the same.
//!
//! `createSpace` makes no space that others can read for such an account, and
//! `updateSpace` opens none, because nobody could check what the account
//! writes there. `importSpaceMeta` takes in the same space with the same
//! policy. The person has then a space that others are let in to and in which
//! this server refuses every record of their own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod space_support;

use serde_json::json;
use space_support::mover::{
    ALL, META, NOTE, REPO, archive, assert_taken, bring, earlier, kept, named, notes,
};
use space_support::oauth::{Client, now};
use space_support::{Person, World, by_members, start};

/// The account is active and its identity names no key for spaces. One that is
/// not active is being moved, and that has to go on working: see
/// `an_account_that_is_not_active_and_whose_spaces_are_not_on_moves_all_the_same`.
#[test]
fn an_archive_opens_no_space_that_is_refused_any_other_way() {
    let world = World::new();
    let ann = Person::new("ann", "pds.test");
    let server = start(&world, "pds.test", &[&ann]);
    let app = Client::public(1);
    let session = server.sign_in(&ann, &app, ALL);
    let mut document = Vec::new();
    let other = ann.document().to_string();
    let other = other.replace("#atproto_kem", "#other_kem");
    let other = solarpds_drisl::from_json(other.as_bytes()).unwrap();
    assert!(other.encode(&mut document));
    let store = server.store();
    store
        .set_identity(&ann.did, Some(&ann.handle), &document, now() * 1_000_000)
        .unwrap();
    assert!(!store.spaces_on(&server.account(&ann)).unwrap());

    // One that nobody else can read needs no key.
    let own = ann.space("own");
    let personal = json!({"$type": "com.atproto.personalspace.policy"});
    let brought = bring(&session, META, &kept(&own, &personal, &[], &[]));
    assert_taken(&brought, "a personal one");
    let policy = by_members(false, false);
    let made = session.post(
        "com.atproto.space.createSpace",
        &json!({"spaceType": "com.example.room", "skey": "made", "policy": policy}),
    );
    assert_eq!(named(&made), (400, "InvalidRequest".into()));
    let brought = bring(
        &session,
        META,
        &kept(&ann.space("brought"), &policy, &[], &[]),
    );
    // What becomes of it if it is taken in.
    let written = session.post(
        "com.atproto.space.createRecord",
        &json!({"space": ann.space("brought"), "repo": ann.did, "collection": NOTE,
                "record": {"$type": NOTE, "text": "hello"}}),
    );
    assert_eq!(
        (brought.status, named(&brought).1),
        (400, "InvalidRequest".to_owned()),
        "it was taken in, and a record in it is answered {}: {}",
        written.status,
        written.text()
    );
    assert!(brought.text().contains("spaces are not turned on"));
    // And nothing is left of it.
    let there = session.get("com.atproto.space.listSpaces?spaceType=com.example.room");
    assert_eq!(there.status, 200, "{}", there.text());
    assert!(!there.text().contains("/brought"), "{}", there.text());
    assert!(there.text().contains(&own), "{}", there.text());

    // A personal one is the account's own business, and what is in it can be
    // brought as well. Nobody is refused who may bring nothing with other words
    // than before.
    let notes = notes(1, 3);
    let mine = archive(&ann.did, &own, earlier(), &notes);
    assert_taken(&bring(&session, REPO, &mine), "what is in a personal one");
    let theirs = "at:space/did:plc:zzzzzzzzzzzzzzzzzzzzzzzz/com.example.room/main";
    let theirs = archive(&ann.did, theirs, earlier(), &notes);
    assert_eq!(named(&bring(&session, REPO, &theirs)).0, 400);
    let little = Client::public(2);
    let little = server.sign_in(&ann, &little, "atproto");
    assert_eq!(named(&bring(&little, REPO, &theirs)).0, 403);
    let none = archive(&ann.did, &ann.space("none"), earlier(), &notes);
    let none = named(&bring(&session, REPO, &none));
    assert_eq!(none, (400, "SpaceNotFound".into()));
}
