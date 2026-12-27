//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! The preferences this server keeps are private, and an app that asks for
//! `transition:generic` is said to "read and change your private
//! preferences". One that asks for the same by its method is not. The page
//! then has only the name of the method, among those of Bluesky's service,
//! and names eight in the order of the alphabet: eight that come first,
//! which need not exist, leave "and 2 more" in its place. Private messages
//! are said in words however they are asked for.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, form, request, start};
use serde_json::json;

/// Whose the methods for preferences are said to be.
const APPVIEW: &str = "did:web:api.bsky.app%23bsky_appview";
/// What reads the preferences kept here.
const GET: &str = "app.bsky.actor.getPreferences";
/// What changes them.
const PUT: &str = "app.bsky.actor.putPreferences";

/// What the page says an app that asks for these methods could do, before
/// anything on it is pressed. The app then does it.
fn said(name: &str, methods: &[&str]) -> String {
    let server = start(name);
    let methods: Vec<String> = methods.iter().map(|m| format!("lxm={m}")).collect();
    let scope = format!("atproto rpc?{}&aud={APPVIEW}", methods.join("&"));
    let app = Client::public(1);
    app.publish(&server.world, &scope);
    let pushed = app.push(&server, &scope, &[]);
    assert_eq!(pushed.status, 201, "{}", pushed.text());
    let request_uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
    let query = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
    let from = "Sec-Fetch-Site: cross-site\r\n";
    let page = request(
        &server,
        "GET",
        &format!("/oauth/authorize?{query}"),
        from,
        "",
    );
    assert_eq!(page.status, 200, "{}", page.text());

    let tokens = app.sign_in(&server, &scope);
    let hidden = json!({"preferences": [
        {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true},
    ]});
    let put = app.procedure(&server, &tokens.access, PUT, &hidden);
    assert_eq!(put.status, 200, "{}", put.text());
    let got = app.call(&server, &tokens.access, "GET", GET, "", "");
    assert_eq!(got.json(), hidden);

    let text = page.text();
    let (_, text) = text.split_once("What it could do").unwrap();
    let (text, _) = text.split_once("<details>").unwrap();
    text.to_owned()
}

#[test]
fn an_app_cannot_hide_that_it_would_read_and_change_the_private_preferences() {
    let first: Vec<String> = (1..=8).map(|n| format!("a.example.first{n}")).collect();
    let mut methods: Vec<&str> = first.iter().map(String::as_str).collect();
    methods.extend([GET, PUT]);
    let said = said("review21-app-prefs-hidden", &methods);
    assert!(
        said.to_ascii_lowercase().contains("preferences"),
        "the page says only this: {said}"
    );
}

#[test]
fn an_app_that_asks_for_the_private_preferences_alone_is_said_to_by_the_names_of_the_methods() {
    let said = said("review21-app-prefs-named", &[GET, PUT]);
    assert!(said.contains(GET) && said.contains(PUT), "{said}");
}
