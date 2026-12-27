//! Review of 4f3ff35. A rule that holds and that no test held.
//!
//! The page has a hidden field that says of which account it was said that it
//! is switched off, and Allow is taken only if that is the one that signs in
//! (`allow` in `asking.rs`). With the field asked only whether anything is in
//! it, every other test passes, and where two people's accounts are both off,
//! one who corrects the handle on a page that spoke of the other's account
//! lets the app read their own with nothing said of it.
//!
//! The control: with the same page, the account it spoke of is let in.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
mod review22_grants_support;

use oauth_support::{DID, HANDLE, Reply, Server, add_account, now, start};
use review22_grants_support::{app, open, press, pushed};

const OTHER: &str = "did:plc:pppppppppppppppppppppppp";
const OFF: &str = "This account is switched off on this server.";

/// A server with two accounts, both switched off, the other one's password,
/// and a page that has said so of the first.
fn told(name: &str) -> (Server, String, Reply) {
    let server = start(name);
    let store = server.store();
    add_account(&store, OTHER, "other.test");
    let other = store.account(OTHER).unwrap().unwrap();
    let at = now() * 1_000_000;
    let password = store.set_account_password(&other, false, at).unwrap();
    store.deactivate(DID, at).unwrap();
    store.deactivate(OTHER, at).unwrap();
    let app = app();
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    assert!(!page.text().contains(OFF), "nobody has said whose it is");
    let page = allow(&server, &page, HANDLE, &server.password);
    assert_eq!(page.status, 400);
    assert!(page.text().contains(OFF));
    (server, password, page)
}

fn allow(server: &Server, page: &Reply, handle: &str, password: &str) -> Reply {
    let fields = [
        ("handle", handle),
        ("password", password),
        ("action", "allow"),
    ];
    press(server, page, &fields)
}

#[test]
fn what_was_said_of_one_account_does_not_let_an_app_in_to_another_that_is_off() {
    let (server, password, page) = told("review23-truth-off-other");
    let answer = allow(&server, &page, "other.test", &password);
    assert_eq!(answer.status, 400, "{}", answer.text());
    assert!(answer.text().contains(OFF));
    // That page has said it of the other one.
    let answer = allow(&server, &answer, "other.test", &password);
    assert_eq!(answer.status, 303, "{}", answer.text());
}

#[test]
fn control_the_account_it_was_said_of_is_let_in() {
    let (server, _, page) = told("review23-truth-off-same");
    let answer = allow(&server, &page, HANDLE, &server.password);
    assert_eq!(answer.status, 303, "{}", answer.text());
}
