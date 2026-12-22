//! Review of 58add5f. A rule that holds and that no test held.
//!
//! A refresh whose `client_assertion` does not check with the session's key
//! is told that the session is over only if it checks with a key that is in
//! the app's document now (`by_a_new_key` in `desk.rs`). The difference is
//! whether the app throws its session away. With the second half left out,
//! so that whatever does not check is told `invalid_grant` once the document
//! has been read, every other test passes, and one assertion that was
//! spoilt would sign someone out of their app.
//!
//! The second test is the control, as in `review21_thief_same_kid.rs`.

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

/// Signs in to an app with a key, and refreshes with an assertion by another
/// key of the same name, which is in the app's document or is not. Says how
/// that was answered, and then the app itself.
fn answered(name: &str, published: bool) -> ((u16, String), u16) {
    let server = start(name);
    let app = Client::keyed(1);
    app.publish(&server.world, SCOPE);
    let tokens = app.sign_in(&server, SCOPE);
    let tokens = app.refresh(&server, &tokens.refresh).tokens();

    let kid = app.signs.as_ref().unwrap().0.clone();
    let other = Client {
        id: app.id.clone(),
        key: SigningKey::from_bytes(Curve::P256, &app.key.to_bytes()).unwrap(),
        signs: Some((
            kid,
            SigningKey::from_bytes(Curve::P256, &[0x55; 32]).unwrap(),
        )),
        ..Client::public(1)
    };
    if published {
        other.publish(&server.world, SCOPE);
        // Someone else signs in, for which the document is read again.
        let pushed = other.push(&server, SCOPE, &[]);
        assert_eq!(pushed.status, 201, "{}", pushed.text());
    }
    let told = other.refresh(&server, &tokens.refresh).error();
    (told, app.refresh(&server, &tokens.refresh).status)
}

#[test]
fn an_assertion_by_a_key_nobody_knows_does_not_say_that_the_session_is_over() {
    let (told, then) = answered("review22-truth-nobody", false);
    assert_eq!(told.1, "invalid_client", "{told:?}");
    assert_eq!(then, 200, "the app itself goes on");
}

#[test]
fn an_assertion_by_the_apps_new_key_does() {
    let (told, _) = answered("review22-truth-new-key", true);
    assert_eq!(told, (400, "invalid_grant".into()));
}
