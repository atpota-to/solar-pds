//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! An app that has lost its signing key, or had it stolen, makes another and
//! calls it what the last one was called: the reference client's own README
//! names its keys `key1`, `key2` and `key3`, whatever is in them. Those
//! signed in to it hold sessions tied to the key that is gone. docs/oauth.md
//! says that such an app is told to have them sign in again. It is told that
//! only if the new key has a new name; under the old name every refresh is
//! answered `invalid_client`, which the reference client takes for a passing
//! fault, so that it keeps the session and is refused for as long as it asks.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::*;
use solarpds_repo::{Curve, SigningKey};

const SCOPE: &str = "atproto repo:app.bsky.feed.post";

/// The same app with another key to say who it is with, called `name`.
fn with_a_new_key(app: &Client, name: &str) -> Client {
    Client {
        id: app.id.clone(),
        key: SigningKey::from_bytes(Curve::P256, &app.key.to_bytes()).unwrap(),
        signs: Some((
            name.into(),
            SigningKey::from_bytes(Curve::P256, &[0x55; 32]).unwrap(),
        )),
        ..Client::public(1)
    }
}

/// Signs in to an app with a key called `k1`, has the app put a new one
/// called `name` in its document in place of that, and says what it is
/// answered with the new one, when it refreshes.
fn told(server: &Server, name: &str) -> (u16, String) {
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(server, SCOPE);
    let tokens = app.refresh(server, &tokens.refresh).tokens();

    let app = with_a_new_key(&app, name);
    app.publish(&server.world, SCOPE);
    // It is a key the server takes, for whoever signs in to the app next.
    let pushed = app.push(server, SCOPE, &[]);
    assert_eq!(pushed.status, 201, "{}", pushed.text());
    app.refresh(server, &tokens.refresh).error()
}

#[test]
fn an_app_with_a_new_key_by_a_new_name_is_told_to_have_people_sign_in_again() {
    let server = start("thief-new-kid");
    assert_eq!(told(&server, "k2"), (400, "invalid_grant".into()));
}

#[test]
fn an_app_with_a_new_key_by_the_old_name_is_told_to_have_people_sign_in_again() {
    let server = start("thief-same-kid");
    assert_eq!(told(&server, "k1"), (400, "invalid_grant".into()));
}

#[test]
fn an_app_with_a_new_key_by_the_old_name_is_not_refused_for_ever() {
    let server = start("thief-same-kid-ever");
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    let app = with_a_new_key(&app, "k1");
    app.publish(&server.world, SCOPE);
    // A day of asking every half hour. Every six hours the document is due
    // to be read again, and it has not had the session's key in it since
    // morning.
    let mut answers = Vec::new();
    for _ in 0..48 {
        let half_an_hour = 30 * 60 * 1_000_000i64;
        rusqlite::Connection::open(&server.path)
            .unwrap()
            .execute(
                "UPDATE oauth_session SET created = created - ?1, refreshed = refreshed - ?1,
                     expires = expires - ?1, key_checked = key_checked - ?1",
                [half_an_hour],
            )
            .unwrap();
        answers.push(app.refresh(&server, &tokens.refresh).error());
    }
    assert!(
        answers.contains(&(400, "invalid_grant".into())),
        "told only {:?}, {} times",
        answers[0],
        answers.len()
    );
}
