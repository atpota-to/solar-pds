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
use space_support::mover::{ALL, META, NOTE, assert_taken, bring, kept, named};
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
}
