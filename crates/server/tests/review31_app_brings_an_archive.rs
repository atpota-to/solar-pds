//! Review of 5e56bf4. What a page says an app cannot do while an account is
//! switched off, or while its spaces are not on, an app can do with an
//! archive.
//!
//! Beside the buttons the page for an account that is switched off says that
//! an app "cannot change the records until the account is switched on again".
//! `com.atproto.space.importRepo` takes an archive for such an account, so
//! that a move can be made, and puts it in the place of all that the person
//! has in a space. `importSpaceMeta` does the same with who is in a space of
//! theirs and what they may do there, which is what the space opens to when
//! the account is switched on again.
//!
//! The page for an account whose spaces are not on says that this server
//! "refuses" what an app would write in spaces that others keep, "whatever
//! you choose here". It does not refuse an archive of one.
//!
//! To mend it is to have both sentences say what is so: that an app with
//! leave to write there can put a copy from elsewhere in the place of what is
//! in a space. Or to have the two methods look at whether the account is on,
//! and leave moving to the command line.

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
use solarpds_drisl::to_json;
use solarpds_repo::{Curve, SigningKey};
use space_support::by_members;
use space_support::mover::{archive, bytes, earlier, kept};
use space_support::oauth::{self as oauth_support, Client, DID, HOST, ORIGIN, Server};
use space_support::oauth::{form, now, read_reply, start};
use std::collections::BTreeSet;
use std::io::Write;

/// A diary: its type, and what goes in it.
const DIARY: &str = "com.example.diary";
/// See [`DIARY`].
const ENTRY: &str = "com.example.entry";
/// All an app needs to keep a diary for someone.
const KEEPS: &str = "atproto space:com.example.diary?collection=*&manage=create&manage=update";

/// What an app may ask for, and whether that lets it bring an archive.
const ASKS: [(&str, bool); 10] = [
    ("atproto", false),
    ("atproto repo:*", false),
    ("atproto space:com.example.diary?action=read", false),
    (
        "atproto space:com.example.diary?collection=com.example.entry",
        false,
    ),
    (
        "atproto space:com.example.diary?collection=*&action=read_self&action=create\
         &action=update&action=delete",
        false,
    ),
    (
        "atproto space:com.example.diary?action=read&manage=create&manage=delete",
        false,
    ),
    ("atproto space:com.example.diary?collection=*", true),
    // What the one leaves out the other gives.
    (
        "atproto space:com.example.diary?collection=*&action=read&action=create \
         space:*?collection=*&action=update&action=delete",
        true,
    ),
    (
        "atproto space:com.example.diary?action=read_self&manage=create&manage=update",
        true,
    ),
    (
        "atproto space:com.example.diary?action=read_self&manage=create \
         space:*?authority=*&manage=update&action=read_self",
        true,
    ),
];

/// An app somebody has let in.
struct In<'s> {
    server: &'s Server,
    app: Client,
    access: String,
}

impl In<'_> {
    /// Asks a query.
    fn get(&self, nsid: &str, parameters: &[(&str, &str)]) -> oauth_support::Reply {
        let target = format!("{nsid}?{}", form(parameters));
        self.app
            .call(self.server, &self.access, "GET", &target, "", "")
    }

    /// Asks a procedure and has it done.
    fn does(&self, nsid: &str, input: &Value) {
        let done = self.app.procedure(self.server, &self.access, nsid, input);
        assert_eq!(done.status, 200, "{nsid}: {}", done.text());
    }

    /// Brings an archive.
    fn brings(&self, nsid: &str, archive: &[u8]) -> oauth_support::Reply {
        let mut stream = oauth_support::connect(self.server);
        let url = format!("{ORIGIN}/xrpc/{nsid}");
        let proof = self.app.proof("POST", &url, Some(&self.access), json!({}));
        write!(
            stream,
            "POST /xrpc/{nsid} HTTP/1.1\r\nHost: {HOST}\r\nDPoP: {proof}\r\n\
             Authorization: DPoP {}\r\nContent-Type: application/vnd.dasl.star\r\n\
             Content-Length: {}\r\n\r\n",
            self.access,
            archive.len()
        )
        .unwrap();
        let _ = stream.write_all(archive);
        read_reply(&mut stream, false)
    }

    /// The texts of the person's own records in a space, in order.
    fn entries(&self, space: &str) -> Vec<String> {
        let there = self.get(
            "com.atproto.space.listRecords",
            &[("space", space), ("repo", DID)],
        );
        let mut texts: Vec<String> = there.json()["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|record| record["value"]["text"].as_str().unwrap().to_owned())
            .collect();
        texts.sort();
        texts
    }

    /// Who is in a space of the person's own.
    fn members(&self, space: &str) -> Value {
        let there = self.get("com.atproto.memberspace.listMembers", &[("space", space)]);
        assert_eq!(there.status, 200, "{}", there.text());
        there.json()["members"].clone()
    }
}

/// Has the person let an app in with the page, and gives it with what the
/// page said.
fn let_in<'s>(server: &'s Server, scope: &str) -> (In<'s>, String) {
    let app = app();
    // What it declares is read once, so it is all that any of them here ask.
    let all = ASKS.iter().map(|(scope, _)| *scope).chain([KEEPS, scope]);
    let all: BTreeSet<&str> = all.flat_map(|scope| scope.split(' ')).collect();
    let all: Vec<&str> = all.into_iter().collect();
    app.publish(&server.world, &all.join(" "));
    let page = open(server, &pushed(server, &app, scope, &[]));
    assert_eq!(page.status, 200, "{}", page.text());
    let access = app.exchange(server, &code(&allow(server, &page))).tokens();
    let said = plain(&page.text());
    let app = In {
        server,
        access: access.access,
        app,
    };
    (app, said)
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
    let doc = bytes(&doc);
    store.set_kem_key(&account, &[9; 32]).unwrap();
    let handle = account.handle.as_deref();
    store
        .set_identity(DID, handle, &doc, now() * 1_000_000)
        .unwrap();
    assert!(store.spaces_on(&account).unwrap());
}

/// An entry of a diary.
fn entry(text: &str) -> Value {
    json!({"$type": ENTRY, "text": text})
}

/// An archive of what the person has in a space, with one entry in it.
fn one_entry(space: &str, text: &str) -> Vec<u8> {
    let records = [(format!("{ENTRY}/one"), bytes(&entry(text)))];
    archive(DID, space, earlier(), &records.into())
}

/// A server where the person keeps a diary with two entries that nobody else
/// can read, and has since switched the account off.
fn off_with_a_diary(name: &str) -> (Server, String) {
    let server = start(name);
    switch_on(&server);
    let (keeper, _) = let_in(&server, KEEPS);
    keeper.does(
        "com.atproto.space.createSpace",
        &json!({"spaceType": DIARY, "skey": "self", "policy": by_members(false, false)}),
    );
    let space = format!("at:space/{DID}/{DIARY}/self");
    for (rkey, text) in [("mon", "Monday"), ("tue", "Tuesday")] {
        keeper.does(
            "com.atproto.space.createRecord",
            &json!({"space": space, "repo": DID, "collection": ENTRY, "rkey": rkey,
                    "record": entry(text)}),
        );
    }
    drop(keeper);
    server.store().deactivate(DID, now() * 1_000_000).unwrap();
    (server, space)
}

/// What the page says of an account that is switched off.
const CANNOT: &str = "It cannot change the records until the account is switched on again.";
/// What it says where an app can bring an archive.
const EXCEPT: &str = "It cannot change the records until the account is switched on again, except \
                      that it can replace what you have in a space, or who is in one, with a copy \
                      it brings.";

#[test]
fn an_app_on_an_account_that_is_off_cannot_change_what_is_in_a_space_if_the_page_says_so() {
    let (server, space) = off_with_a_diary("review31-app-off-records");
    let (app, said) = let_in(&server, KEEPS);
    let before = app.entries(&space);
    assert_eq!(before, ["Monday", "Tuesday"]);
    let archive = one_entry(&space, "What the app would have me say");
    let answer = app.brings("com.atproto.space.importRepo", &archive);
    let after = app.entries(&space);
    assert!(
        !said.contains(CANNOT) || after == before,
        "the page said {CANNOT:?}, and the app has {after:?} where there was {before:?}: {}",
        answer.status
    );
    // A move needs it done, so it is the page that has to say so.
    assert_eq!(after, ["What the app would have me say"]);
    assert!(said.contains(EXCEPT), "{said}");
}

#[test]
fn nor_who_is_in_one() {
    let (server, space) = off_with_a_diary("review31-app-off-members");
    let (app, said) = let_in(&server, KEEPS);
    assert_eq!(app.members(&space), json!([]));
    let stranger = "did:plc:zzzzzzzzzzzzzzzzzzzzzzzz";
    let meta = kept(&space, &by_members(false, false), &[stranger], &[]);
    let answer = app.brings("com.atproto.space.importSpaceMeta", &meta);
    let after = app.members(&space);
    // The sentence is of records, and a policy that is published and each
    // member of it are records too.
    assert!(
        !said.contains(CANNOT) || after == json!([]),
        "the page said {CANNOT:?}, and the app has let in {after}: {}",
        answer.status
    );
    assert_ne!(after, json!([]));
    assert!(said.contains(EXCEPT), "{said}");
}

/// The page is as short as it was for an app that can bring none.
#[test]
fn the_page_says_it_of_every_app_that_can_bring_an_archive_and_of_few_others() {
    let (server, space) = off_with_a_diary("review31-app-off-says");
    let who = by_members(false, false);
    let repo = one_entry(&space, "What the app would have me say");
    let meta = kept(&space, &who, &[], &[]);
    for (scope, says) in ASKS {
        let (app, said) = let_in(&server, scope);
        assert_eq!(said.contains(EXCEPT), says, "{scope}: {said}");
        assert_eq!(said.contains(CANNOT), !says, "{scope}: {said}");
        let brought = [
            app.brings("com.atproto.space.importRepo", &repo),
            app.brings("com.atproto.space.importSpaceMeta", &meta),
        ];
        let can = brought.iter().any(|answer| answer.status == 200);
        assert_eq!(can, says, "{scope}: {}", brought[0].text());
    }
}

#[test]
fn nor_put_anything_in_anothers_space_where_the_page_says_it_is_refused() {
    let server = start("review31-app-not-on");
    let scope = "atproto space:com.example.diary?authority=*&collection=*";
    let (app, said) = let_in(&server, scope);
    let refuses = "Until they are switched on this server refuses that, whatever you choose here.";
    assert!(said.contains(refuses), "{said}");
    let space = format!("at:space/did:plc:zzzzzzzzzzzzzzzzzzzzzzzz/{DIARY}/self");
    let answer = app.brings(
        "com.atproto.space.importRepo",
        &one_entry(&space, "What the app would have me say"),
    );
    assert_ne!(
        (answer.status, app.entries(&space).len()),
        (200, 1),
        "the page said {refuses:?}"
    );
    assert_eq!(answer.status, 400, "{}", answer.text());
    assert!(answer.text().contains("spaces are not turned on"));
}
