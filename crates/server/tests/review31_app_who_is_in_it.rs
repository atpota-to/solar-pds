//! Review of 5e56bf4. An app that the page says would "see which there are,
//! and read what you put there" is told who else is in the person's own
//! spaces, and what each may do there.
//!
//! `read_self` is the least an app can ask for in a space, and is what one
//! asks for that wants no more than the person's own records. With it an app
//! gets `listMembers`, `getSpace` and `exportSpaceMeta` of the spaces the
//! person keeps, as the proposal and the reference have it: whoever the
//! person has let in, by DID, though the space tells nobody that. Nothing on
//! the page says so, and the words that describe scopes promise that "where a
//! short line cannot be exact it says more than the scope gives, never less".
//!
//! To mend it is to say in the line of a person's own spaces, and of all
//! spaces "for those you keep yourself", that the app sees their settings and
//! who is in them.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod review22_grants_support;
mod space_support;

use review22_grants_support::{allow, app, code, open, plain, pushed};
use serde_json::{Value, json};
use solarpds_drisl::{from_json, to_json};
use solarpds_repo::{Curve, SigningKey};
use space_support::by_members;
use space_support::oauth::{self as oauth_support, Client, DID, Server, form, now, start};

/// Somebody who was let into the space.
const FRIEND: &str = "did:plc:zzzzzzzzzzzzzzzzzzzzzzzz";

/// The permission to keep spaces, with which the person's own are made.
const KEEPS: &str = "space:com.example.diary?collection=*&manage=create&manage=update";

/// Three ways to ask for the least there is, and one to read everything, which
/// was said to be no more than that.
const LEAST: [&str; 4] = [
    "space:com.example.diary?action=read_self",
    "space:com.example.diary?action=read_self&skey=self",
    "space:com.example.diary?action=read_self&authority=*",
    "space:com.example.diary?action=read",
];

/// Has the person let an app in with the page, and gives it with its access
/// token and what the page said.
fn let_in(server: &Server, scope: &str) -> (Client, String, String) {
    let app = app();
    let scope = &format!("atproto {scope}");
    app.publish(
        &server.world,
        &format!("atproto {KEEPS} {}", LEAST.join(" ")),
    );
    let page = open(server, &pushed(server, &app, scope, &[]));
    assert_eq!(page.status, 200, "{}", page.text());
    let answer = allow(server, &page);
    let access = app.exchange(server, &code(&answer)).tokens().access;
    (app, access, plain(&page.text()))
}

/// Switches the account's spaces on, as `solarpds spaces on` does.
fn switch_on(server: &Server) {
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let key = SigningKey::from_bytes(Curve::P256, &[9; 32]).unwrap();
    let mut doc = Vec::new();
    to_json(&store.did_doc(&account).unwrap().unwrap(), &mut doc).unwrap();
    let mut doc: Value = serde_json::from_slice(&doc).unwrap();
    doc["verificationMethod"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": format!("{DID}#atproto_kem"),
            "type": "Multikey",
            "controller": DID,
            "publicKeyMultibase": key.public().to_multikey(),
        }));
    let doc = from_json(doc.to_string().as_bytes()).unwrap();
    let mut bytes = Vec::new();
    assert!(doc.encode(&mut bytes));
    store.set_kem_key(&account, &[9; 32]).unwrap();
    let handle = account.handle.as_deref();
    store
        .set_identity(DID, handle, &bytes, now() * 1_000_000)
        .unwrap();
}

#[test]
fn an_app_that_is_told_who_is_in_a_persons_spaces_is_said_to_be_on_the_page() {
    let server = start("review31-app-who");
    switch_on(&server);
    let (keeper, access, _) = let_in(&server, KEEPS);
    let space = format!("at:space/{DID}/com.example.diary/self");
    for (nsid, input) in [
        (
            "com.atproto.space.createSpace",
            json!({"spaceType": "com.example.diary", "skey": "self",
                   "policy": by_members(false, false)}),
        ),
        (
            "com.atproto.memberspace.putMembers",
            json!({"space": space, "members": [{"did": FRIEND, "read": true, "write": false}]}),
        ),
    ] {
        let done = keeper.procedure(&server, &access, nsid, &input);
        assert_eq!(done.status, 200, "{nsid}: {}", done.text());
    }

    let mut untold = Vec::new();
    for scope in LEAST {
        let (app, access, page) = let_in(&server, scope);
        let line = page
            .split("<li>")
            .find(|line| line.contains("com.example.diary space"))
            .unwrap()
            .split("</li>")
            .next()
            .unwrap();
        for nsid in [
            "com.atproto.memberspace.listMembers",
            "com.atproto.space.exportSpaceMeta",
        ] {
            let target = format!("{nsid}?{}", form(&[("space", &space)]));
            let told = app.call(&server, &access, "GET", &target, "", "");
            let names = String::from_utf8_lossy(&told.body).contains(FRIEND);
            let said = line.contains("settings") && line.contains("who is in");
            if names && !said {
                untold.push(format!(
                    "{nsid} with {scope}, of which the page said {line:?}"
                ));
            }
        }
    }
    assert!(
        untold.is_empty(),
        "who is in the space was told to an app that was not said to get it:\n{}",
        untold.join("\n")
    );
}
