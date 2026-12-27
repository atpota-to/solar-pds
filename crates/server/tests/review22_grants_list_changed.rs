//! Review of 58add5f. What is said here was so there, and is mended since.
//!
//! A pushed request holds the places of what the app asks for in its own
//! list, and a hash of that whole list. So a change to any other part of the
//! list ends every sign-in under way, once the document is read again: an app
//! that puts a new version of itself out, which will ask for one more thing,
//! turns away whoever is at the page for the old one. The page then says that
//! the app's document "no longer fits what it asked for", which is not so:
//! everything asked for is still there, word for word and in its place.
//!
//! At 2af7278 the request held the scopes themselves, and these went through.
//! A hash of what was asked, in place of the hash of the list, takes the same
//! sixteen bytes and lets them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
mod review22_grants_support;

use oauth_support::start;
use review22_grants_support::{allow, app, code, forget_apps, open, plain, pushed};

/// What the app's document lists when it asks.
const LIST: &str = "atproto repo:com.example.note blob:image/* rpc:com.example.get?aud=*";
/// What it asks for.
const ASKED: &str = "atproto repo:com.example.note";

/// What the page says a second time, once the document has become `to`, and
/// what pressing Allow on the page from before comes to. Each is a status,
/// with the scope the app is given or else the words on the page.
fn after(name: &str, to: &str) -> [(u16, String); 2] {
    let server = start(name);
    let app = app();
    app.publish(&server.world, LIST);
    let address = pushed(&server, &app, ASKED, &[]);
    let page = open(&server, &address);
    assert_eq!(page.status, 200, "{}", page.text());
    app.publish(&server.world, to);
    // The copy of the old one is kept, so nothing has changed yet.
    assert_eq!(open(&server, &address).status, 200);

    forget_apps(&server, 1);
    let again = open(&server, &address);
    let pressed = allow(&server, &page);
    let said = |text: String| {
        let (_, text) = text.split_once("<h1>").unwrap();
        plain(text)
    };
    let given = if pressed.status == 303 {
        let tokens = app.exchange(&server, &code(&pressed));
        tokens.json()["scope"].as_str().unwrap().to_owned()
    } else {
        said(pressed.text())
    };
    [(again.status, said(again.text())), (pressed.status, given)]
}

#[test]
fn an_app_that_lists_one_more_scope_than_before_is_not_told_that_what_it_asked_for_is_gone() {
    for (n, to) in [
        format!("{LIST} repo:com.example.new"),
        LIST.replace(" rpc:com.example.get?aud=*", ""),
    ]
    .iter()
    .enumerate()
    {
        let [(status, page), pressed] = after(&format!("review22-grants-more-{n}"), to);
        assert!(
            to.starts_with(ASKED),
            "all of what was asked for is still in the list, where it was"
        );
        assert!(
            status == 200,
            "the document lists {to:?} and the app asked for {ASKED:?}, and the page is {status}: {page}"
        );
        assert_eq!(pressed, (303, ASKED.into()));
    }
}

#[test]
fn an_app_is_given_what_it_asked_for_and_nothing_else_whatever_its_list_becomes() {
    // Read again and found the same.
    let [(status, _), pressed] = after("review22-grants-same", LIST);
    assert_eq!((status, pressed), (200, (303, ASKED.into())));
    for (n, to) in [
        // Another scope in the same place, wider or only spelt otherwise.
        LIST.replace("repo:com.example.note", "repo:*"),
        LIST.replace("repo:com.example.note", "repo:com.example.notE"),
        LIST.replace("repo:com.example.note", "repo?collection=com.example.note"),
        // What was asked for is gone from the list.
        LIST.replace(" repo:com.example.note", ""),
        // Lists that are no lists.
        LIST.replace("atproto ", "atproto  "),
        format!("{LIST} "),
        format!("{LIST} repo:com.example.note"),
        String::new(),
    ]
    .iter()
    .enumerate()
    {
        let [(status, _), (pressed, said)] = after(&format!("review22-grants-other-{n}"), to);
        assert!(matches!(status, 400 | 503), "{to:?}: {status}");
        assert!(matches!(pressed, 400 | 503), "{to:?}: {pressed} {said}");
        assert!(said.contains("No app was let in."), "{to:?}: {said}");
    }
}
