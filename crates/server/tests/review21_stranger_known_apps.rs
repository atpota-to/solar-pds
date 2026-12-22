//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! What a stranger can learn of the apps people here use.
//!
//! An app that someone is signed in to is outside the count of what one
//! network may have asked in five minutes. So a network that has used up its
//! count is told "too many" about any app that nobody here is signed in to,
//! and is answered about the others. The stranger needs no account, no key
//! and nothing of the app's but its id, which is public.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{CALLBACK, Client, Reply, Server, form, request, start, unique};

/// The stranger's address, as the proxy in front of the server tells it.
const STRANGER: &str = "X-Forwarded-For: 192.0.2.1\r\n";

/// Asks to begin a sign-in as the app called `id`, from the stranger.
fn ask(server: &Server, id: &str) -> Reply {
    let challenge = "c".repeat(43);
    let fields = [
        ("client_id", id),
        ("response_type", "code"),
        ("redirect_uri", CALLBACK),
        ("scope", "atproto"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ];
    let headers = format!("{STRANGER}Content-Type: application/x-www-form-urlencoded\r\n");
    request(server, "POST", "/oauth/par", &headers, &form(&fields))
}

/// An app with a document of its own.
fn app(server: &Server, name: &str) -> Client {
    let app = Client {
        id: format!("https://app.example.com/{name}.json"),
        ..Client::public(1)
    };
    app.publish(&server.world, "atproto");
    app
}

/// Uses up what the stranger's network may have asked for, about apps that
/// are not there.
fn use_up(server: &Server) {
    for _ in 0..30 {
        let id = format!("https://app.example.com/{}.json", unique());
        assert_eq!(ask(server, &id).status, 400);
    }
}

#[test]
fn a_stranger_is_told_the_same_of_an_app_someone_here_uses_as_of_one_nobody_does() {
    let mut server = start("stranger-known");
    let used = app(&server, "used");
    let unused = app(&server, "unused");
    used.sign_in(&server, "atproto");
    // The next day: nothing of either app is in memory.
    server.restart();
    use_up(&server);
    let (used, unused) = (ask(&server, &used.id), ask(&server, &unused.id));
    assert_eq!(
        (used.status, used.text()),
        (unused.status, unused.text()),
        "the first is an app someone here is signed in to, and the stranger can tell"
    );
}

#[test]
fn a_stranger_is_told_the_same_of_two_apps_that_nobody_here_uses() {
    let mut server = start("stranger-unknown");
    let one = app(&server, "one");
    let other = app(&server, "other");
    server.restart();
    use_up(&server);
    let (one, other) = (ask(&server, &one.id), ask(&server, &other.id));
    assert_eq!((one.status, one.text()), (other.status, other.text()));
}
