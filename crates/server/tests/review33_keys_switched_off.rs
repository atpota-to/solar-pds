//! Third review, of the mend for pages-2: docs/oauth.md says that an app cannot
//! change the records of an account that is switched off, that it can set the
//! preferences and upload files all the same, and that it has to have been given
//! leave for them. Every procedure that writes is asked here, by an app that was
//! given all there is and by one that was given nothing.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
mod review22_grants_support;

use oauth_support::{DID, now, start};
use review22_grants_support::app;
use serde_json::{Value, json};

/// Every procedure that changes something and takes JSON, with what it would do
/// if it were let.
fn changes() -> Vec<(&'static str, Value)> {
    let post =
        json!({"$type": "app.bsky.feed.post", "text": "x", "createdAt": "2026-01-01T00:00:00Z"});
    let of = "app.bsky.feed.post";
    let space = format!("at:space/{DID}/com.example.room/one");
    let note = json!({"$type": "com.example.note", "text": "x"});
    let policy = json!({"$type": "com.atproto.memberspace.policy", "publicRead": true});
    let to = |more: Value| {
        let mut input = json!({"space": space, "repo": DID});
        input
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        input
    };
    vec![
        (
            "com.atproto.repo.createRecord",
            json!({"repo": DID, "collection": of, "record": post}),
        ),
        (
            "com.atproto.repo.putRecord",
            json!({"repo": DID, "collection": of, "rkey": "self", "record": post}),
        ),
        (
            "com.atproto.repo.deleteRecord",
            json!({"repo": DID, "collection": of, "rkey": "self"}),
        ),
        (
            "com.atproto.repo.applyWrites",
            json!({"repo": DID, "writes": [
            {"$type": "com.atproto.repo.applyWrites#create", "collection": of, "value": post}]}),
        ),
        (
            "com.atproto.space.createRecord",
            to(json!({"collection": "com.example.note", "record": note})),
        ),
        (
            "com.atproto.space.putRecord",
            to(json!({"collection": "com.example.note", "rkey": "a", "record": note})),
        ),
        (
            "com.atproto.space.deleteRecord",
            to(json!({"collection": "com.example.note", "rkey": "a"})),
        ),
        (
            "com.atproto.space.applyWrites",
            to(json!({"writes": [
            {"$type": "com.atproto.space.applyWrites#create", "collection": "com.example.note", "value": note}]})),
        ),
        ("com.atproto.space.clearRecords", to(json!({}))),
        (
            "com.atproto.space.createSpace",
            to(json!({"type": "com.example.room", "skey": "one", "policy": policy})),
        ),
        (
            "com.atproto.space.updateSpace",
            to(json!({"policy": policy})),
        ),
        ("com.atproto.space.deleteSpace", to(json!({}))),
        (
            "com.atproto.space.removeWriter",
            to(json!({"did": "did:web:a.test"})),
        ),
        (
            "com.atproto.memberspace.putMembers",
            to(json!({"members": []})),
        ),
        (
            "com.atproto.memberspace.removeMembers",
            to(json!({"members": []})),
        ),
    ]
}

#[test]
fn what_the_docs_say_of_an_account_that_is_off_is_so() {
    let all = "atproto transition:generic \
               space:*?authority=*&collection=*&manage=create&manage=update&manage=delete";
    // It was let in before the account was switched off, or after that.
    for (n, (scope, may), before) in [
        (0, (all, true), true),
        (1, (all, true), false),
        (2, ("atproto", false), true),
        (3, ("atproto", false), false),
    ] {
        let server = start(&format!("review33-keys-off-{n}"));
        let off = || server.store().deactivate(DID, now() * 1_000_000).unwrap();
        let app = app();
        app.publish(&server.world, scope);
        if !before {
            off();
        }
        let access = app.sign_in(&server, scope).access;
        if before {
            off();
        }
        let rev = server.store().account(DID).unwrap().unwrap().rev;
        for (what, input) in changes() {
            let reply = app.procedure(&server, &access, what, &input);
            let said = format!("{n} {what}: {} {}", reply.status, reply.text());
            assert!([401, 403].contains(&reply.status), "{said}");
            assert!(!may || said.contains("AccountDeactivated"), "{said}");
        }
        assert_eq!(server.store().account(DID).unwrap().unwrap().rev, rev);
        let mine = json!({"preferences": [
            {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true},
        ]});
        let put = app.procedure(&server, &access, "app.bsky.actor.putPreferences", &mine);
        let (upload, image) = ("com.atproto.repo.uploadBlob", "Content-Type: image/png\r\n");
        let file = app.call(&server, &access, "POST", upload, image, "xxxx");
        let due = if may { 200 } else { 403 };
        assert_eq!((put.status, file.status), (due, due), "{n}");
    }
}
