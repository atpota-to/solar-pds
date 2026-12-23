//! Second review, of the mend for app-2. docs/oauth.md says what an app can
//! still change in an account that is switched off: "nothing, but for one thing
//! that a move needs", which is to put an archive in the place of what is in a
//! space. The page itself says less, that it cannot change the records. An
//! earlier review found the difference: preferences and files can be written.
//!
//! With `SOLARPDS_REVIEW32_PAGES` a folder, pages with the longest lines that
//! the mends made are written into it, to be looked at in a browser.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;
mod review22_grants_support;

use oauth_support::{DID, now, start};
use review22_grants_support::{app, open, pushed};
use serde_json::json;

/// What the docs say of it, on one line.
fn docs() -> String {
    let at = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/oauth.md");
    let text = std::fs::read_to_string(at).unwrap();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn what_the_docs_say_an_app_cannot_change_in_an_account_that_is_off_it_cannot() {
    let server = start("review32-pages-docs-off");
    server.store().deactivate(DID, now() * 1_000_000).unwrap();
    let app = app();
    let scope = "atproto transition:generic";
    app.publish(&server.world, scope);
    let access = app.sign_in(&server, scope).access;

    let mine = json!({"preferences": [
        {"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true},
    ]});
    let put = app.procedure(&server, &access, "app.bsky.actor.putPreferences", &mine);
    let get = "app.bsky.actor.getPreferences";
    let got = app.call(&server, &access, "GET", get, "", "");
    let (upload, image) = ("com.atproto.repo.uploadBlob", "Content-Type: image/png\r\n");
    let file = app.call(&server, &access, "POST", upload, image, "xxxx");
    let says = docs().contains("and can change nothing, but for one thing that a move needs");
    let changed = got.text().contains("adultContentPref") || file.status == 200;
    assert!(
        !(says && changed),
        "docs/oauth.md says that an app can change nothing, but for what is in spaces. \
         Preferences: {}, and now {}. A file: {}",
        put.status,
        got.text(),
        file.status
    );
}

#[test]
fn pages_to_look_at() {
    let far = "did:web:the-forum-of-a-very-long-name.community.example.com";
    let long = "com.example.averylongnameforanapp.withpartsthatgoon.recordOfSomeKind";
    let lists = [
        "atproto space:*?authority=*&collection=*&manage=create&manage=update&manage=delete".into(),
        format!(
            "atproto space:{long}?authority={far}&skey={}&collection={long}&collection={long}Two&manage=create&manage=update&manage=delete",
            "k".repeat(300)
        ),
        format!(
            "atproto space:*?authority=self&collection={long}&collection={long}Two&collection={long}Three&action=read_self&action=create&manage=delete space:{long}?authority=*&collection=*&action=read space:*?authority={far}&collection=*&manage=update"
        ),
    ];
    let mut server = start("review32-pages-look");
    for off in [false, true] {
        if off {
            server.store().deactivate(DID, now() * 1_000_000).unwrap();
        }
        for (at, scope) in lists.iter().enumerate() {
            server.restart();
            let app = app();
            app.publish(&server.world, scope);
            let page = open(&server, &pushed(&server, &app, scope, &[]));
            assert_eq!(page.status, 200, "{}", page.text());
            if let Some(folder) = std::env::var_os("SOLARPDS_REVIEW32_PAGES") {
                let name = format!("page-{at}-{}.html", if off { "off" } else { "on" });
                std::fs::write(std::path::Path::new(&folder).join(name), page.text()).unwrap();
            }
        }
    }
}
