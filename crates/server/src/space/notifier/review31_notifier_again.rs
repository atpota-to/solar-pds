//! Someone joins a group, leaves it, and joins again. The site writes down
//! that they have, and in the next breath asks the group's host whether it
//! knows. The first word waits for that. The reference has every write wait
//! until its host was told.

use super::round::tests::{rests, two, writers};
use crate::oauth_support::Client;
use crate::space_support::Ill;
use serde_json::json;
use std::time::Duration;

#[test]
fn whoever_joins_again_is_known_to_have_when_their_server_says_that_it_is_written() {
    let two = two();
    // The group's host is some way off.
    let far = Ill::Slow(Duration::from_millis(250));
    two.world.make("home.test", far);
    let app = Client::public(3);
    let scope = "atproto space:com.example.room?authority=*&skey=*&collection=com.example.confirmation&action=create&action=update&action=delete";
    let session = two.away.server.sign_in(&two.ben, &app, scope);
    let at = json!({
        "space": two.space,
        "repo": two.ben.did,
        "collection": "com.example.confirmation",
        "rkey": "self",
    });
    let join = |when: &str| {
        let mut input = at.clone();
        input["record"] = json!({"$type": "com.example.confirmation", "createdAt": when});
        input["validate"] = false.into();
        let reply = session.post("com.atproto.space.putRecord", &input);
        assert_eq!(reply.status, 200, "{}", reply.text());
        // What the site asks for at once: is the newest of him known there?
        let known = writers(&two.home, &two.space);
        let store = two.away.server.store();
        let account = two.away.server.account(&two.ben);
        let space = solarpds_syntax::SpaceRef::new(&two.space).unwrap();
        let head = store.space_head(&account, space).unwrap().unwrap();
        known == [(two.ben.did.clone(), head.rev.to_string())]
    };
    let first = join("2026-12-01T00:00:00.000Z");
    rests(&two.away);
    let left = session.post("com.atproto.space.deleteRecord", &at);
    assert_eq!(left.status, 200, "{}", left.text());
    rests(&two.away);
    let again = join("2026-12-02T00:00:00.000Z");
    assert_eq!((first, again), (true, true), "known when it was answered");
}
