//! Review of 58add5f. What is said here was so there, and is mended since.
//!
//! An app that signs in to an account that is switched off can read all of
//! it, and "the page says so". It says so only if the page knows whose
//! account it is before anyone has typed it: on a server with one account,
//! or when the app names one. Where two people have accounts, an app that
//! names nobody has the person see a page that says it would learn a handle
//! and an id, "which are public", lets itself in with one press of Allow, and
//! reads what nobody else can.
//!
//! What the page said when it did was not so either: that the app "cannot
//! write to it". Such an account's records cannot be written, but its private
//! preferences can, and so can files, and the app can still have tokens to act
//! as the person elsewhere. The line right after it said that Allow lets the
//! app do everything above, where the first thing is to change every record.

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
use review22_grants_support::{allow, app, code, open, plain, press, pushed};
use serde_json::json;

/// What the page says of an account that is switched off.
const OFF: &str = "This account is switched off on this server.";

/// A server whose account is switched off, with another beside it or not.
fn off(name: &str, two: bool) -> Server {
    let server = start(name);
    let store = server.store();
    if two {
        add_account(&store, "did:plc:pppppppppppppppppppppppp", "other.test");
    }
    store.deactivate(DID, now() * 1_000_000).unwrap();
    server
}

/// Presses Allow on each page there is, up to three, until the app is let
/// in. The answer, and whether any page said that the account is off.
fn let_in(server: &Server, first: Reply) -> (Reply, bool) {
    let mut page = first;
    let mut said = false;
    for _ in 0..3 {
        said |= page.text().contains(OFF);
        page = allow(server, &page);
        if page.status == 303 {
            return (page, said);
        }
    }
    panic!("never let in: {}", page.text());
}

#[test]
fn someone_with_an_account_that_is_off_is_told_so_before_an_app_can_read_it_where_there_are_two() {
    let server = off("review22-grants-off-two", true);
    let app = app();
    app.publish(&server.world, "atproto");
    let page = open(&server, &pushed(&server, &app, "atproto", &[]));
    assert_eq!(page.status, 200, "{}", page.text());
    let (answer, said) = let_in(&server, page);
    let tokens = app.exchange(&server, &code(&answer)).tokens();

    let target = format!("com.atproto.sync.getRepo?did={DID}");
    let anyone = oauth_support::request(&server, "GET", &format!("/xrpc/{target}"), "", "");
    assert_eq!(anyone.error(), (400, "RepoDeactivated".into()));
    let apps = app.call(&server, &tokens.access, "GET", &target, "", "");
    assert!(
        apps.status != 200 || said,
        "the app has the whole repo, {} bytes, and no page said it would",
        apps.body.len()
    );
}

#[test]
fn someone_with_an_account_that_is_off_is_told_so_where_the_page_knows_whose_it_is() {
    for (name, two, more) in [
        ("review22-grants-off-one", false, &[][..]),
        ("review22-grants-off-hint", true, &[("login_hint", HANDLE)]),
    ] {
        let server = off(name, two);
        let app = app();
        app.publish(&server.world, "atproto");
        let page = open(&server, &pushed(&server, &app, "atproto", more));
        assert!(let_in(&server, page).1, "{name}");
    }
}

#[test]
fn what_the_page_says_an_app_cannot_change_in_an_account_that_is_off_it_cannot() {
    let server = off("review22-grants-off-writes", false);
    let app = app();
    let scope = "atproto transition:generic";
    app.publish(&server.world, scope);
    let page = open(&server, &pushed(&server, &app, scope, &[]));
    let page_text = plain(&page.text());
    assert!(page_text.contains("It cannot change the records until the account is switched on"));
    let said = page_text.contains("but cannot write to it");
    let (answer, _) = let_in(&server, page);
    let access = app.exchange(&server, &code(&answer)).tokens().access;

    // Its records it cannot.
    let post = json!({
        "repo": DID,
        "collection": "app.bsky.feed.post",
        "record": {"$type": "app.bsky.feed.post", "text": "", "createdAt": "2026-12-22T00:00:00.000Z"},
    });
    let wrote = app.procedure(&server, &access, "com.atproto.repo.createRecord", &post);
    assert_eq!(wrote.error(), (401, "AccountDeactivated".into()));

    let mine = json!({"preferences": [
        {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true},
    ]});
    let put = app.procedure(&server, &access, "app.bsky.actor.putPreferences", &mine);
    let got = app.call(
        &server,
        &access,
        "GET",
        "app.bsky.actor.getPreferences",
        "",
        "",
    );
    let image = "Content-Type: image/png\r\n";
    let file = app.call(
        &server,
        &access,
        "POST",
        "com.atproto.repo.uploadBlob",
        image,
        "xxxx",
    );
    let elsewhere =
        "com.atproto.server.getServiceAuth?aud=did:web:other.example&lxm=com.example.write";
    let token = app.call(&server, &access, "GET", elsewhere, "", "");
    assert!(
        !said || (put.status, file.status, token.status) == (401, 401, 401),
        "the page said that it cannot write to the account. Preferences {}, which are now {}, a \
         file {}, a token to act as its owner elsewhere {}",
        put.status,
        got.text(),
        file.status,
        token.status
    );
}

#[test]
fn the_page_does_not_say_that_allow_gives_everything_above_where_some_of_it_is_said_not_to_be_given()
 {
    let server = off("review22-grants-everything", false);
    let app = app();
    let scope = "atproto transition:generic space:com.example.x?for=ever";
    app.publish(&server.world, scope);
    let page = plain(&open(&server, &pushed(&server, &app, scope, &[])).text());
    let (_, could) = page.split_once("<h2>What it could do</h2>").unwrap();
    let (could, after) = could.split_once("<h2>").unwrap();
    assert!(could.contains("Asked for, but not given"), "{page}");
    assert!(
        after.contains("What it could do then is said above.") && !after.contains("everything"),
        "{after}"
    );
}

/// The account can be switched off while the page is open, too, and whoever
/// types its handle in another form means the same one.
#[test]
fn someone_is_told_so_if_it_is_switched_off_once_the_page_is_open_however_they_name_it() {
    for (n, typed) in [HANDLE, DID, "@Owner.Test "].into_iter().enumerate() {
        let server = start(&format!("review22-grants-off-late-{n}"));
        let app = app();
        app.publish(&server.world, "atproto");
        let page = open(&server, &pushed(&server, &app, "atproto", &[]));
        assert!(!page.text().contains(OFF));
        server.store().deactivate(DID, now() * 1_000_000).unwrap();
        let password = server.password.clone();
        let fields = [
            ("handle", typed),
            ("password", &password),
            ("action", "allow"),
        ];
        let told = press(&server, &page, &fields);
        assert_eq!(told.status, 400);
        assert!(told.text().contains(OFF), "{}", told.text());
        assert_eq!(press(&server, &told, &fields).status, 303, "{typed}");
    }
}
