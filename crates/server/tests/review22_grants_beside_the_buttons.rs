//! Review of 58add5f. What is said here was so there, and is mended since.
//!
//! The app writes the address, so it can have a small window open at the
//! password field with who is asking out of sight. Chromium is told not to,
//! and for those that do not know the header the page names the app beside the
//! buttons. It did if the app has a document. An app can also say that it runs
//! on this device, which takes no document, and then the line beside the
//! buttons was "Allow lets it do everything": who "it" is, and that the
//! address after must not be copied anywhere, was said only at the top.
//! Whoever would have someone copy that address picks this kind.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
mod review22_grants_support;

use oauth_support::{Client, start};
use review22_grants_support::{app, open, plain, pushed};

/// What there is on the page from the password field to the buttons, which a
/// window opened at `#password` shows.
fn beside(name: &str, app: &Client) -> String {
    let server = start(name);
    app.publish(&server.world, "atproto transition:generic");
    let page = open(
        &server,
        &pushed(&server, app, "atproto transition:generic", &[]),
    );
    assert_eq!(page.status, 200, "{}", page.text());
    let page = plain(&page.text());
    let (_, from) = page.split_once("id=\"password\"").unwrap();
    let (beside, _) = from.split_once("If nothing happens").unwrap();
    beside.to_owned()
}

#[test]
fn an_app_that_says_it_runs_on_this_device_is_said_to_beside_the_buttons_too() {
    let redirect_uri = "http://127.0.0.1:8080/cb";
    let app = Client {
        id: format!(
            "http://localhost?redirect_uri={redirect_uri}&scope=atproto+transition:generic"
        ),
        redirect_uri: redirect_uri.into(),
        ..app()
    };
    let beside = beside("review22-grants-beside-device", &app);
    assert!(
        beside.contains("this device"),
        "nothing says who would be let in: {beside}"
    );
    assert!(
        beside.contains("Never copy the address you are sent to into another page."),
        "{beside}"
    );
}

#[test]
fn an_app_with_a_document_is_named_beside_the_buttons() {
    let beside = beside("review22-grants-beside-named", &app());
    assert!(beside.contains("app.example.com"), "{beside}");
    // It is sent to its own site, and there is nothing to copy.
    assert!(!beside.contains("Never copy"), "{beside}");
}
