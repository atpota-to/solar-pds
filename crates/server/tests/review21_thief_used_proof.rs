//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! A proof that has been used moves a session on all the same.
//!
//! Someone reads one refresh as it goes by, in a proxy's log say, and does
//! not have the key it was signed with. Sent again as it was, it is answered
//! as it was, which is meant: a browser that lost the answer does that. But
//! the answer has the next refresh token in it, and the same proof is taken
//! with that one too, and then with the one after. The app is two behind by
//! then, and at its next refresh it is taken for a thief and signed out.
//!
//! `session.rs` says of whoever saw a request go by that it "must not be
//! enough to sign anyone out", and `dpop.rs` that no proof is used twice.
//! The first test asks for that. The second shows that the same reader, with
//! only the token he read, is refused as he should be.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::*;
use serde_json::json;

const SCOPE: &str = "atproto repo:app.bsky.feed.post";

/// Sends a refresh with a proof made before.
fn send(server: &Server, app: &Client, proof: &str, token: &str) -> Reply {
    let headers = format!("DPoP: {proof}\r\nContent-Type: application/x-www-form-urlencoded\r\n");
    let fields = [
        ("client_id", app.id.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", token),
    ];
    let reply = request(server, "POST", "/oauth/token", &headers, &form(&fields));
    app.heed(reply)
}

/// Signs in, and refreshes with a proof that is kept, as a log would keep
/// it. Returns the refresh token that was sent, the proof, and what the app
/// got.
fn read_on_its_way(server: &Server, app: &Client) -> (String, String, Tokens) {
    let first = app.sign_in(server, SCOPE);
    let proof = app.proof("POST", &format!("{ORIGIN}/oauth/token"), None, json!({}));
    let tokens = send(server, app, &proof, &first.refresh).tokens();
    (first.refresh, proof, tokens)
}

#[test]
fn whoever_reads_one_refresh_on_its_way_cannot_sign_the_app_out_with_it() {
    let server = start("thief-used-proof");
    let app = Client::public(1);
    let (mut token, proof, tokens) = read_on_its_way(&server, &app);

    // The reader has that one request, and what he is answered. He never
    // makes a proof.
    let mut said = Vec::new();
    for _ in 0..3 {
        let reply = send(&server, &app, &proof, &token);
        said.push(reply.error());
        if reply.status == 200 {
            token = reply.tokens().refresh;
        }
    }

    let reply = app.refresh(&server, &tokens.refresh);
    assert_eq!(
        reply.status,
        200,
        "the reader was answered {said:?}, and then the app: {}",
        reply.text()
    );
}

#[test]
fn whoever_has_only_the_token_of_a_refresh_is_refused_and_changes_nothing() {
    let server = start("thief-token-alone");
    let app = Client::public(1);
    let (token, _, tokens) = read_on_its_way(&server, &app);
    let reader = Client::public(2);
    for token in [&token, &tokens.refresh] {
        let reply = reader.refresh(&server, token);
        assert_eq!(reply.error(), (400, "invalid_grant".into()));
    }
    app.refresh(&server, &tokens.refresh).tokens();
}
