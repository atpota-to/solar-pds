//! Signing in with OAuth, from the request an app pushes to the writes it
//! makes, over real connections.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, start};
use serde_json::json;

#[test]
fn an_app_signs_in_writes_refreshes_and_signs_out() {
    let server = start("oauth-whole");
    let app = Client::public(1);
    app.publish(&server.world, "atproto repo:app.bsky.feed.post");

    let pushed = app.push(&server, "atproto repo:app.bsky.feed.post", &[]);
    assert_eq!(pushed.status, 201, "{}", pushed.text());
    assert_eq!(pushed.json()["expires_in"], 300);

    let tokens = app.sign_in(&server, "atproto repo:app.bsky.feed.post");
    let me = app.call(
        &server,
        &tokens.access,
        "GET",
        "com.atproto.server.getSession",
        "",
        "",
    );
    assert_eq!(me.status, 200, "{}", me.text());
    assert_eq!(me.json()["did"], DID);

    let post = |access: &str, collection: &str| {
        let record =
            json!({"$type": collection, "text": "hello", "createdAt": "2026-12-22T00:00:00Z"});
        app.procedure(
            &server,
            access,
            "com.atproto.repo.createRecord",
            &json!({"repo": DID, "collection": collection, "record": record, "validate": false}),
        )
    };
    let made = post(&tokens.access, "app.bsky.feed.post");
    assert_eq!(made.status, 200, "{}", made.text());
    let refused = post(&tokens.access, "app.bsky.feed.like");
    assert_eq!(refused.error(), (403, "ScopeMissingError".into()));

    let again = app.refresh(&server, &tokens.refresh).tokens();
    assert_ne!(again.refresh, tokens.refresh);
    assert_eq!(post(&again.access, "app.bsky.feed.post").status, 200);

    let out = app.post(&server, "/oauth/revoke", &[("token", &again.refresh)]);
    assert_eq!((out.status, out.text().as_str()), (200, "{}"));
    let over = post(&again.access, "app.bsky.feed.post");
    assert_eq!(over.error(), (401, "invalid_token".into()));
    let over = app.refresh(&server, &again.refresh);
    assert_eq!(over.error(), (400, "invalid_grant".into()));
}
