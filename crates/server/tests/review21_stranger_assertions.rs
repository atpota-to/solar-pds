//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! An app that signs in with a key of its own (private_key_jwt) sends a
//! signed assertion with its pushed request, and the server remembers each
//! so that none is used twice. The list it keeps them on holds 512, 64 for
//! any one client id, and when it is full a pushed request is refused rather
//! than something forgotten.
//!
//! Anyone can publish a document with a key in it, and the list counts the
//! requests of a client that is beginning a sign-in the same as any other.
//! So eight documents and about five hundred requests, from a single
//! address, keep the list full and stop the owner from starting a sign-in to
//! any app that has a key, while the apps already signed in carry on
//! refreshing.
//!
//! The control shows the same owner signing in when the list is not kept
//! full.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, Server, start};

/// The scope the apps ask for.
const SCOPE: &str = "atproto repo:app.bsky.feed.post";

/// Publishes nine documents with keys and pushes as many requests as one app
/// may with each, from one address, as a stranger can. The list of assertions
/// has room for eight times as many. Each document is read once and then the
/// requests are judged from memory, so none of this takes up the address's
/// turns to have other servers asked.
fn fill(server: &Server) {
    for crowd in 0..9 {
        let stranger = Client {
            id: format!("https://stranger.example.com/{crowd}.json"),
            ..Client::keyed(1)
        };
        stranger.publish(&server.world, SCOPE);
        for _ in 0..64 {
            stranger.push(server, SCOPE, &[]);
        }
    }
}

#[test]
fn a_stranger_cannot_stop_the_owner_starting_a_sign_in_to_an_app_with_a_key() {
    let server = start("stranger-assertions");
    // The app the owner wants to sign in to: one with a key, whose document
    // is where its id says.
    let owner = Client {
        id: "https://owner.example.com/app.json".into(),
        ..Client::keyed(7)
    };
    owner.publish(&server.world, SCOPE);

    fill(&server);

    // The owner begins a sign-in to their app. Nothing is wrong with the
    // request; it should be taken.
    let reply = owner.push(&server, SCOPE, &[]);
    assert_eq!(
        reply.status,
        201,
        "the owner's sign-in is taken: {} {}",
        reply.status,
        reply.text()
    );
}

/// The control: with the list not kept full, the same sign-in is taken.
#[test]
fn the_owner_starts_a_sign_in_to_an_app_with_a_key_when_the_list_is_free() {
    let server = start("stranger-assertions-free");
    let owner = Client {
        id: "https://owner.example.com/app.json".into(),
        ..Client::keyed(7)
    };
    owner.publish(&server.world, SCOPE);
    assert_eq!(owner.push(&server, SCOPE, &[]).status, 201);
}
