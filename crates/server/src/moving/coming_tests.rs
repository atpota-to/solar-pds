//! An account of a `did:web` that comes in: its document is at its own host, and its owner
//! publishes the new one there once all is copied.

use crate::oauth_support::{Reply, common, now, read_reply};
use crate::space_support::{Person, Server, World, patience, start};
use common::Repo;
use serde_json::{Value as Json, json};
use solarpds_repo::Curve;
use solarpds_store::{DOOR_BYTES, Seen, Terms};
use std::io::Write as _;
use std::net::TcpStream;

const HOST: &str = "pds.test";
const DOCUMENT: &str = "https://me.test/.well-known/did.json";
const JSON: &str = "application/json";

/// Asks with a body of this kind.
fn post(server: &Server, nsid: &str, token: &str, kind: &str, body: &[u8]) -> Reply {
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    let head = format!(
        "POST /xrpc/{nsid} HTTP/1.1\r\nHost: {HOST}\r\n{token}Content-Type: {kind}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    read_reply(&mut stream, false)
}

/// What somebody's document has here, as the store keeps it.
fn seen(person: &Person) -> Seen {
    let document = solarpds_drisl::from_json(person.document().to_string().as_bytes()).unwrap();
    let server = format!("https://{}", person.host);
    Seen::of_document(&document, Some(&server), Some(&person.handle)).unwrap()
}

/// The refusal of something with these words.
#[track_caller]
fn refused(reply: &Reply, status: u16, words: &str) {
    assert_eq!(reply.status, status, "{}", reply.text());
    assert!(reply.text().contains(words), "{}", reply.text());
}

#[test]
fn an_account_of_a_did_web_comes_in_once_its_document_says_so() {
    let world = World::new();
    let server = start(&world, HOST, &[]);
    let me = Person {
        did: "did:web:me.test".into(),
        key: common::key(),
        ..Person::new("me", "old.test")
    };
    world.put(DOCUMENT, me.document().to_string());
    let store = server.store();
    let terms = Terms {
        to: None,
        handle: Some(me.handle.clone()),
        directory: "http://127.0.0.1:1".into(),
        recovery_keys: Vec::new(),
        drop_keys: Vec::new(),
        leave_missing_blobs: false,
        replace_posts: false,
        most: DOOR_BYTES,
    };
    let before = store.before(&me.did).unwrap();
    let time = now() * 1_000_000;
    let opened = store.open_door(&before, &seen(&me), &terms, None, false, time);
    let pass = opened.unwrap().1.unwrap();

    // The key that signs for it is the one of its document.
    let create = "com.atproto.server.createAccount";
    let wish = json!({"did": me.did, "handle": me.handle, "password": pass}).to_string();
    let aud = format!("did:web:{HOST}");
    let made = |by: &Person| {
        let token = by.service_token(&aud, create, json!({}));
        post(&server, create, &token, JSON, wish.as_bytes())
    };
    let other = me.with_key(Curve::K256, 9);
    refused(&made(&other), 401, "BadJwtSignature");
    let made = made(&me);
    assert_eq!(made.status, 200, "{}", made.text());
    let token = made.json()["accessJwt"].as_str().unwrap().to_owned();
    let token = format!("Authorization: Bearer {token}\r\n");
    let ask = |nsid: &str, body: &[u8]| post(&server, nsid, &token, JSON, body);
    let car = Repo::build(&me.did, 3, 1).car();
    let import = "com.atproto.repo.importRepo";
    let brought = post(&server, import, &token, "application/vnd.ipld.car", &car);
    assert_eq!(brought.status, 200, "{}", brought.text());

    // It has no rotation keys, and nothing that somebody could sign for it.
    let wanted = "com.atproto.identity.getRecommendedDidCredentials";
    let wanted = server.ask("GET", wanted, &token, "");
    assert_eq!(wanted.status, 200, "{}", wanted.text());
    assert_eq!(wanted.json().get("rotationKeys"), None);
    let submit = "com.atproto.identity.submitPlcOperation";
    let said = ask(submit, br#"{"operation":{}}"#);
    refused(&said, 400, DOCUMENT);
    let message = said.json()["message"].as_str().unwrap().to_owned();
    let document = message.split_once("activateAccount: ").unwrap().1;
    let document: Json = serde_json::from_str(document).unwrap();
    assert_eq!(document["id"], json!(me.did));

    let is_active = || {
        let store = server.store();
        let account = store.account(&me.did).unwrap().unwrap();
        store.account_status(&account).unwrap().is_none()
    };
    let activate = "com.atproto.server.activateAccount";
    refused(&ask(activate, b""), 400, "https://old.test");
    // One that names this server with another key is not enough.
    let mut wrong = document.clone();
    wrong["verificationMethod"] = me.document()["verificationMethod"].clone();
    world.put(DOCUMENT, wrong.to_string());
    refused(&ask(activate, b""), 400, "another signing key");
    // Nor one that cannot be read.
    world.put(DOCUMENT, "no document");
    assert_eq!(ask(activate, b"").status, 503);
    assert!(!is_active());
    // What was said is what has to be there.
    world.put(DOCUMENT, document.to_string());
    let done = ask(activate, b"");
    assert_eq!(done.status, 200, "{}", done.text());
    assert!(is_active());
    let account = server.store().account(&me.did).unwrap().unwrap();
    assert_eq!(account.handle.as_deref(), Some(&*me.handle));
    assert!(server.store().spaces_on(&account).unwrap());
}
