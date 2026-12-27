//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! `transition:generic` is said not to reach private messages nor
//! `com.atproto.server.createAccount`, and a session is said never to get a
//! service token for a method it was not given. It gets one for all of them
//! by leaving `lxm` out: `getServiceAuth` then makes a token that names no
//! method, for the messages' own service too, and the page said nothing of
//! messages. The page itself takes any method of that service for the
//! messages, if an `rpc:` scope asks for it.
//!
//! What the token opens is for whoever is given it to say. The reference's
//! own reader of these tokens refuses one with no method where it expects
//! one, and so does this server. Nothing here was tried on the real service.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, Reply, claims, form, request, start};
use serde_json::Value;

/// Where Bluesky's private messages are.
const MESSAGES: &str = "did:web:api.bsky.chat";
/// A method there.
const LIST: &str = "chat.bsky.convo.listConvos";

/// Signs an app in with `scope` and has it ask for a service token.
fn asked(name: &str, scope: &str, query: &str) -> Reply {
    let server = start(name);
    let app = Client::public(1);
    app.publish(&server.world, scope);
    let tokens = app.sign_in(&server, scope);
    let target = format!("com.atproto.server.getServiceAuth?{query}");
    app.call(&server, &tokens.access, "GET", &target, "", "")
}

#[test]
fn an_app_not_given_the_messages_gets_no_token_for_every_method_of_their_service() {
    let reply = asked(
        "review21-app-any-messages",
        "atproto transition:generic",
        &format!("aud={MESSAGES}"),
    );
    let token = reply.json()["token"].as_str().map(claims);
    assert!(
        reply.status == 403,
        "{}: a token that names no method, for {MESSAGES}: {token:?}",
        reply.status
    );
}

#[test]
fn an_app_not_given_the_messages_gets_no_token_for_one_method_of_their_service() {
    let reply = asked(
        "review21-app-one-messages",
        "atproto transition:generic",
        &format!("aud={MESSAGES}&lxm={LIST}"),
    );
    assert_eq!(reply.error(), (403, "ScopeMissingError".into()));
}

#[test]
fn an_app_given_the_messages_gets_a_token_for_them_and_the_page_says_so() {
    let scope = "atproto transition:generic transition:chat.bsky";
    let reply = asked(
        "review21-app-given-messages",
        scope,
        &format!("aud={MESSAGES}&lxm={LIST}"),
    );
    assert_eq!(reply.status, 200, "{}", reply.text());
    let token = claims(reply.json()["token"].as_str().unwrap());
    assert_eq!(token["lxm"], Value::from(LIST));

    // The page says so of this one, and of any method at that service, and
    // has not a word of messages for `transition:generic` by itself.
    let any = format!("atproto rpc:*?aud={MESSAGES}%23bsky_chat");
    for (n, (scope, said)) in [
        (scope, true),
        (any.as_str(), true),
        ("atproto transition:generic", false),
    ]
    .into_iter()
    .enumerate()
    {
        let server = start(&format!("review21-app-messages-page-{n}"));
        let app = Client::public(1);
        app.publish(&server.world, scope);
        let pushed = app.push(&server, scope, &[]);
        assert_eq!(pushed.status, 201, "{}", pushed.text());
        let request_uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
        let query = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
        let address = format!("/oauth/authorize?{query}");
        let from = "Sec-Fetch-Site: cross-site\r\n";
        let page = request(&server, "GET", &address, from, "").text();
        assert_eq!(page.contains("private messages"), said, "{scope}");
    }
}
