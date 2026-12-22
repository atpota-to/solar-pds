//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! An app that asks for `atproto` and nothing else is said to learn "your
//! handle and your account's permanent id, which are public". If the account
//! is switched off on this server, it can also read every record and every
//! file of it, which nobody else can: that is what switching it off is for.
//! The page says of such an account only that an app "cannot write to it".

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HANDLE, Server, Tokens, form, now, request, start};
use serde_json::json;

/// A server with a post in its account, and an app signed in to know who the
/// person is and no more.
fn signed_in(name: &str) -> (Server, Client, Tokens) {
    let server = start(name);
    let writer = Client::public(2);
    writer.publish(&server.world, "atproto repo:*");
    let tokens = writer.sign_in(&server, "atproto repo:*");
    let post = json!({
        "repo": DID,
        "collection": "app.bsky.feed.post",
        "rkey": "3jzfcijpj2z2a",
        "record": {
            "$type": "app.bsky.feed.post",
            "text": "taken back",
            "createdAt": "2026-12-22T00:00:00.000Z",
        },
    });
    let nsid = "com.atproto.repo.createRecord";
    let wrote = writer.procedure(&server, &tokens.access, nsid, &post);
    assert_eq!(wrote.status, 200, "{}", wrote.text());
    let app = Client::public(1);
    app.publish(&server.world, "atproto repo:*");
    let tokens = app.sign_in(&server, "atproto");
    (server, app, tokens)
}

/// What there is to read of an account.
fn reads() -> [String; 3] {
    [
        format!("com.atproto.sync.getRepo?did={DID}"),
        format!(
            "com.atproto.sync.getRecord?did={DID}&collection=app.bsky.feed.post&rkey=3jzfcijpj2z2a"
        ),
        format!("com.atproto.sync.listBlobs?did={DID}"),
    ]
}

/// The page an app that asks for `atproto` alone has the person see.
fn page(server: &Server) -> String {
    let app = Client::public(3);
    let pushed = app.push(server, "atproto", &[]);
    assert_eq!(pushed.status, 201, "{}", pushed.text());
    let request_uri = pushed.json()["request_uri"].as_str().unwrap().to_owned();
    let query = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
    let from = "Sec-Fetch-Site: cross-site\r\n";
    let address = format!("/oauth/authorize?{query}");
    let page = request(server, "GET", &address, from, "");
    assert_eq!(page.status, 200, "{}", page.text());
    assert!(page.text().contains(HANDLE));
    page.text()
}

#[test]
fn an_app_that_may_only_know_whose_account_it_is_reads_no_more_of_one_that_is_off_than_anyone() {
    let (server, app, tokens) = signed_in("review21-app-off");
    server.store().deactivate(DID, now() * 1_000_000).unwrap();
    let page = page(&server);
    let (_, off) = page
        .split_once("This account is switched off on this server.")
        .unwrap();
    let said = off.split_once("</p>").unwrap().0.contains("read");
    for target in reads() {
        let anyone = request(&server, "GET", &format!("/xrpc/{target}"), "", "");
        assert_eq!(anyone.error(), (400, "RepoDeactivated".into()), "{target}");
        let apps = app.call(&server, &tokens.access, "GET", &target, "", "");
        assert!(
            apps.status == 400 || said,
            "{target}: the app is given {} bytes, and the page did not say it would be",
            apps.body.len()
        );
    }
}

#[test]
fn an_app_that_may_only_know_whose_account_it_is_reads_what_anyone_may_while_it_is_on() {
    let (server, app, tokens) = signed_in("review21-app-on");
    let page = page(&server);
    assert!(page.contains("Your handle and your account&#39;s permanent id, which are public"));
    for target in reads() {
        let anyone = request(&server, "GET", &format!("/xrpc/{target}"), "", "");
        let apps = app.call(&server, &tokens.access, "GET", &target, "", "");
        assert_eq!((anyone.status, apps.status), (200, 200), "{target}");
        assert_eq!(anyone.body, apps.body, "{target}");
    }
}
