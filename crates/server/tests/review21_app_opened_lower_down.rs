//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! The app writes the address the person's browser opens, so it can put
//! `#password` at the end of it. The page then opens at the password field,
//! with who is asking and what for above the top of the window. In a pop-up
//! of 420 by 330 pixels, which the app can choose too, all there is to see is
//! the field, Allow and Deny.
//!
//! A browser does this by itself and a test over a socket cannot see it, so
//! what is asked here is whether the page gives an app a place to name:
//! either no field below the heading has an id that is the same on every
//! page, or the page tells browsers to open it at the top whatever the
//! address says, with `Document-Policy: force-load-at-top`.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, Reply, Server, form, request, start};

/// The page for a request that asks for a great deal.
fn page(server: &Server, seed: u8) -> Reply {
    let scope = "atproto transition:generic transition:chat.bsky";
    let app = Client::public(seed);
    app.publish(&server.world, scope);
    let pushed = app.push(server, scope, &[]);
    assert_eq!(pushed.status, 201, "{}", pushed.text());
    let request_uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
    let address = format!(
        "/oauth/authorize?{}",
        form(&[("client_id", &app.id), ("request_uri", &request_uri)])
    );
    let page = request(
        server,
        "GET",
        &address,
        "Sec-Fetch-Site: cross-site\r\n",
        "",
    );
    assert_eq!(page.status, 200, "{}", page.text());
    page
}

/// The ids of what is on a page after its heading.
fn places(page: &Reply) -> Vec<String> {
    let text = page.text();
    let (_, after) = text.split_once("</h1>").unwrap();
    after
        .split(" id=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().to_owned())
        .collect()
}

#[test]
fn an_app_cannot_have_the_page_opened_below_the_name_of_who_asks() {
    let server = start("review21-app-lower");
    let (one, other) = (page(&server, 1), page(&server, 2));
    let at_the_top = one
        .header("document-policy")
        .is_some_and(|policy| policy.contains("force-load-at-top"));
    let same: Vec<String> = places(&one)
        .into_iter()
        .filter(|id| places(&other).contains(id))
        .collect();
    assert!(
        at_the_top || same.is_empty(),
        "an address that ends in any of #{} opens the page there",
        same.join(", #")
    );
}

#[test]
fn a_page_opened_at_its_top_begins_with_who_asks_and_what_for() {
    let server = start("review21-app-top");
    let page = page(&server, 1).text();
    let at = |what: &str| page.find(what).unwrap_or_else(|| panic!("no {what}"));
    assert!(at("<h1><b>app.example.com</b>") < at("What it could do"));
    assert!(at("What it could do") < at("Read and send private messages"));
    assert!(at("Read and send private messages") < at("name=\"password\""));
    assert!(at("name=\"password\"") < at(">Allow</button>"));
}
