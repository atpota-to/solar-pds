//! Review of 4f3ff35. All of this passes there.
//!
//! The page for an app says that an account is switched off, and the form
//! says back which account it said that of, in a hidden field called `off`.
//! No app is let in to such an account by a form that does not. These try to
//! be let in without the page having said it: with `off` naming another
//! account, with it in the page's address, where an app could put it, with it
//! given twice, and with a form from an app's own site. They hold that the
//! field is compared with the account and is not only looked for, which
//! nothing else here did, and that the page is not one to be stuck on.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
mod review22_grants_support;

use oauth_support::{DID, HANDLE, Reply, Server, add_account, form, now, request, start};
use review22_grants_support::{FORM, allow, app, code, open, press, pushed, value};

/// What the page says of an account that is switched off.
const OFF: &str = "This account is switched off on this server.";
/// Another account here, which is switched off as well.
const OTHER: &str = "did:plc:pppppppppppppppppppppppp";

/// A server with two accounts, both switched off, and the page of an app that
/// names neither.
fn both_off(name: &str) -> (Server, oauth_support::Client, String) {
    let server = start(name);
    let store = server.store();
    add_account(&store, OTHER, "other.test");
    for did in [DID, OTHER] {
        store.deactivate(did, now() * 1_000_000).unwrap();
    }
    let app = app();
    app.publish(&server.world, "atproto");
    let address = pushed(&server, &app, "atproto", &[]);
    (server, app, address)
}

/// Whether the app was let in, or its owner was told and it was not.
fn told(reply: &Reply) -> bool {
    assert_eq!(reply.status, 400, "{}", reply.text());
    let page = reply.text();
    assert!(page.contains("No app was let in."), "{page}");
    page.contains(OFF) && value(&page, "off") == DID
}

#[test]
fn a_field_that_says_something_else_was_switched_off_lets_no_app_in() {
    for (n, off) in [
        OTHER,
        "",
        HANDLE,
        "did:plc:",
        "1",
        "DID:PLC:OOOOOOOOOOOOOOOOOOOOOOOO",
    ]
    .into_iter()
    .enumerate()
    {
        let (server, _, address) = both_off(&format!("review23-page-off-other-{n}"));
        let page = open(&server, &address);
        assert!(!page.text().contains(OFF));
        let fields = [
            ("handle", HANDLE),
            ("password", &server.password),
            ("action", "allow"),
            ("off", off),
        ];
        assert!(told(&press(&server, &page, &fields)), "{off}");
    }
}

#[test]
fn a_page_that_said_it_of_one_account_lets_no_app_in_to_another() {
    let (server, _, address) = both_off("review23-page-off-two");
    let wrong = [
        ("handle", "other.test"),
        ("password", "x"),
        ("action", "allow"),
    ];
    // This one says so of the other account.
    let page = press(&server, &open(&server, &address), &wrong);
    assert_eq!(value(&page.text(), "off"), OTHER);
    assert!(told(&allow(&server, &page)));
}

#[test]
fn an_app_cannot_say_it_in_the_pages_address_or_in_a_form_of_its_own() {
    let (server, app, address) = both_off("review23-page-off-app");
    let page = open(&server, &format!("{address}&off={DID}"));
    assert_eq!(page.status, 200, "{}", page.text());
    assert!(!page.text().contains("name=\"off\""), "{}", page.text());
    assert!(told(&allow(&server, &page)));

    let text = page.text();
    let request_uri = value(&text, "request_uri");
    let shown = value(&text, "shown");
    let fields = form(&[
        ("client_id", &app.id),
        ("request_uri", &request_uri),
        ("shown", &shown),
        ("off", DID),
        ("handle", HANDLE),
        ("password", &server.password),
        ("action", "allow"),
    ]);
    for from in ["cross-site", "same-site", "none"] {
        let headers = format!(
            "Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://app.example.com\r\nSec-Fetch-Site: {from}\r\n"
        );
        let reply = request(&server, "POST", "/oauth/authorize", &headers, &fields);
        assert_eq!(reply.status, 403, "{from}: {}", reply.text());
    }
    // Given twice, neither counts.
    let twice = format!("{fields}&off={DID}");
    let reply = request(&server, "POST", "/oauth/authorize", FORM, &twice);
    assert_eq!(reply.status, 400, "{}", reply.text());
    assert!(reply.header("location").is_none());
}

#[test]
fn whoever_reads_it_and_still_wants_to_lets_the_app_in_once() {
    let (server, app, address) = both_off("review23-page-off-once");
    let first = open(&server, &address);
    let second = allow(&server, &first);
    assert!(told(&second));
    let page = second.text();
    assert!(!page.contains(&*server.password), "{page}");
    for field in ["client_id", "request_uri", "shown"] {
        assert_eq!(value(&page, field), value(&first.text(), field));
    }
    // Pressed twice, as someone in a hurry does.
    let (one, two) = (allow(&server, &second), allow(&server, &second));
    assert_eq!((one.status, two.status), (303, 303));
    let tokens = app.exchange(&server, &code(&one)).tokens();
    assert!(!tokens.access.is_empty());
    // The first page again, from a history: nobody is let in by it, and the
    // request it was for is used.
    let again = allow(&server, &first);
    assert_ne!(again.status, 303, "{}", again.text());
    let again = allow(&server, &second);
    assert_ne!(again.status, 303, "{}", again.text());
}

#[test]
fn switching_it_on_and_off_while_the_page_is_open_shuts_nobody_out() {
    let (server, app, address) = both_off("review23-page-off-on-off");
    let store = server.store();
    let mut page = allow(&server, &open(&server, &address));
    assert!(told(&page));
    // On, with a page that says it is off: the app is let in, to less than
    // the page said. A page made in between says nothing, and has to again.
    store.activate(DID, now() * 1_000_000 + 1).unwrap();
    let wrong = [("handle", HANDLE), ("password", "x"), ("action", "allow")];
    page = press(&server, &page, &wrong);
    assert!(!page.text().contains(OFF), "{}", page.text());
    store.deactivate(DID, now() * 1_000_000 + 2).unwrap();
    page = allow(&server, &page);
    assert!(told(&page));
    let answer = allow(&server, &page);
    assert_eq!(answer.status, 303, "{}", answer.text());
    assert_eq!(app.exchange(&server, &code(&answer)).status, 200);
}
