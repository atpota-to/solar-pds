//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! How long the answer to a pushed request is, for apps whose client library
//! reads only so much of one.
//!
//! The answer carries the whole request, sealed, and with it every scope the
//! app asks for. `@atcute/oauth-node-client` (3.2.0, on npm) takes no answer
//! to a pushed request that is over 1,024 bytes: it looks at
//! `content-length`, and throws. The reference's answer is about 100 bytes
//! whatever is asked for, so its authors have no reason to know. An app with
//! a key passes the limit at about 410 characters of scope, which is fifteen
//! kinds of record, or a few `rpc:` scopes that name their service. The
//! person never gets as far as the page.
//!
//! Tried with the library itself: fourteen `repo:` scopes sign in, and
//! fifteen end in `ImproperContentLengthError: response content-length too
//! large` after this server has said 201.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, HANDLE, Server, form, request, start};

/// `PAR_RESPONSE_MAX_SIZE` of `@atcute/oauth-node-client`.
const MOST_ATCUTE_READS: usize = 1024;

/// What an app asks for that is a small client of Bluesky, and names what it
/// needs instead of asking for `transition:generic`.
const A_SMALL_CLIENT: &str = "atproto repo:app.bsky.feed.post repo:app.bsky.feed.like \
    repo:app.bsky.graph.follow blob:*/* \
    rpc:app.bsky.feed.getTimeline?aud=did:web:api.bsky.app%23bsky_appview \
    rpc:app.bsky.feed.getPostThread?aud=did:web:api.bsky.app%23bsky_appview \
    rpc:app.bsky.feed.getPosts?aud=did:web:api.bsky.app%23bsky_appview \
    rpc:app.bsky.feed.getFeed?aud=did:web:api.bsky.app%23bsky_appview \
    rpc:app.bsky.feed.getAuthorFeed?aud=did:web:api.bsky.app%23bsky_appview \
    rpc:app.bsky.feed.searchPosts?aud=did:web:api.bsky.app%23bsky_appview";

/// Pushes a request as that library does, for all that the app's document
/// lists, and says how long the answer is. The page the answer leads to has
/// to open.
fn length_of_the_answer(server: &Server, scope: &str) -> usize {
    let app = Client::keyed(1);
    app.publish(&server.world, scope);
    let more = [
        ("state", "V1StGXR8_Z5jdHi6B-myTQWE"),
        ("login_hint", HANDLE),
    ];
    let pushed = app.push(server, scope, &more);
    assert_eq!(pushed.status, 201, "{}", pushed.text());

    let request_uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
    let query = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
    let page = request(
        server,
        "GET",
        &format!("/oauth/authorize?{query}"),
        "Sec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document\r\n",
        "",
    );
    assert_eq!(page.status, 200, "{}", page.text());
    assert!(page.text().contains("app.example.com"));
    pushed.body.len()
}

#[test]
fn an_app_that_names_what_it_needs_of_bluesky_gets_an_answer_its_client_reads() {
    let server = start("review21-par-small-client");
    let length = length_of_the_answer(&server, A_SMALL_CLIENT);
    assert!(
        length <= MOST_ATCUTE_READS,
        "{} characters of scope came to an answer of {length} bytes",
        A_SMALL_CLIENT.len()
    );
}

/// The control: the same app and the same request, asking for less.
#[test]
fn an_app_that_asks_for_less_gets_an_answer_its_client_reads() {
    for scope in [
        "atproto",
        "atproto transition:generic",
        "atproto repo:app.bsky.feed.post repo:app.bsky.feed.like repo:app.bsky.graph.follow \
         blob:*/* rpc:app.bsky.feed.getTimeline?aud=did:web:api.bsky.app%23bsky_appview",
    ] {
        // A document is kept for ten minutes, so each list has its own server.
        let server = start("review21-par-less");
        let length = length_of_the_answer(&server, scope);
        assert!(length <= MOST_ATCUTE_READS, "{length} bytes for {scope:?}");
    }
}
