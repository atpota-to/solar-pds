//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! While another program has the store's write lock, as `solarpds import` or
//! `move-in` has for as long as it takes to put a repo in, an app that comes
//! for tokens is told 503 with `Retry-After`, that the store is busy and to
//! come again. A person who presses Allow, or Sign out at `/account/apps`, at the
//! same moment is told something else: a page with status 500, "Something
//! went wrong here. This server could not do that, and its log says why."
//! The log says nothing at all.
//!
//! `crates/server/src/oauth/pages.rs` makes a page of a store's error by way
//! of `Fault::from`, "only for the log, which this writes to", and then says
//! that the log has it. For a store that is busy `Fault::from` writes
//! nothing, since nothing is wrong, and its answer, which says so, is thrown
//! away. Nothing was lost, and the same press a minute later works.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, HANDLE, ORIGIN, Reply, Server, form, request, start};

const SCOPE: &str = "atproto repo:app.bsky.feed.post";

/// Sends a form as the page's own.
fn send(server: &Server, path: &str, fields: &[(&str, &str)]) -> Reply {
    let headers = format!(
        "Content-Type: application/x-www-form-urlencoded\r\nOrigin: {ORIGIN}\r\n\
         Sec-Fetch-Site: same-origin\r\n"
    );
    request(server, "POST", path, &headers, &form(fields))
}

/// The value of a hidden field on a page.
fn hidden(page: &Reply, name: &str) -> String {
    let text = page.text();
    let from = format!("name=\"{name}\" value=\"");
    let at = text.find(&from).expect("the field") + from.len();
    let value = &text[at..];
    value[..value.find('"').unwrap()].to_owned()
}

/// A request that has been shown to its person, and what pressing Allow
/// sends.
fn shown(server: &Server, app: &Client) -> Vec<(&'static str, String)> {
    app.publish(&server.world, SCOPE);
    let pushed = app.push(server, SCOPE, &[]);
    let request_uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
    let query = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
    let page = request(server, "GET", &format!("/oauth/authorize?{query}"), "", "");
    assert_eq!(page.status, 200, "{}", page.text());
    vec![
        ("client_id", app.id.clone()),
        ("request_uri", request_uri),
        ("shown", hidden(&page, "shown")),
        ("handle", HANDLE.to_owned()),
        ("password", server.password.clone()),
        ("action", "allow".to_owned()),
    ]
}

fn press(server: &Server, fields: &[(&'static str, String)]) -> Reply {
    let fields: Vec<(&str, &str)> = fields.iter().map(|(n, v)| (*n, v.as_str())).collect();
    send(server, "/oauth/authorize", &fields)
}

/// That a page says to come again, and does not send anyone to a log that
/// has nothing in it.
fn says_later(page: &Reply) {
    let text = page.text();
    let says = text.split("</header>").last().unwrap_or_default();
    assert!(
        !says.contains("its log says why"),
        "{}: {says}",
        page.status
    );
    assert_eq!(page.status, 503, "{says}");
    // Where the page came from is an answer to a form, which a browser does not keep: to go
    // back to it ends at an error of the browser's own.
    assert!(!says.contains("go back"), "{says}");
    assert!(
        says.contains("wait a minute and load this page again"),
        "{says}"
    );
}

#[test]
fn allow_pressed_while_another_program_has_the_store_is_told_to_try_again() {
    let server = start("review21-store-busy-allow");
    let app = Client::public(1);
    let fields = shown(&server, &app);
    let other = rusqlite::Connection::open(&server.path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let page = press(&server, &fields);
    other.execute_batch("ROLLBACK").unwrap();
    says_later(&page);
}

#[test]
fn sign_out_pressed_while_another_program_has_the_store_is_told_to_try_again() {
    let server = start("review21-store-busy-account");
    let app = Client::public(1);
    app.sign_in(&server, SCOPE);
    let other = rusqlite::Connection::open(&server.path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let page = send(
        &server,
        "/account/apps",
        &[
            ("handle", HANDLE),
            ("password", &server.password),
            ("end", "all"),
        ],
    );
    other.execute_batch("ROLLBACK").unwrap();
    says_later(&page);
}

#[test]
fn an_app_is_told_to_come_again_then_and_allow_works_once_the_store_is_free() {
    let server = start("review21-store-busy-control");
    let app = Client::public(1);
    let tokens = app.sign_in(&server, SCOPE);
    let next = Client::public(2);
    let fields = shown(&server, &next);
    let other = rusqlite::Connection::open(&server.path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let reply = app.refresh(&server, &tokens.refresh);
    assert_eq!(reply.error(), (503, "temporarily_unavailable".into()));
    assert!(reply.header("retry-after").is_some());
    other.execute_batch("ROLLBACK").unwrap();
    let page = press(&server, &fields);
    assert_eq!(page.status, 303, "{}", page.text());
}
