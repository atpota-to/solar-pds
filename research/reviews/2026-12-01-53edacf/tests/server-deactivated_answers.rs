//! A deactivated account, as 53edacf answers for it and as the reference
//! (`@atproto/pds` 0.6.1) does, in three places where they differ:
//!
//! - A write is refused with `AccountDeactivated` and status 400; the
//!   reference refuses it in `AuthVerifier.findAccount` with
//!   `AuthRequiredError`, status 401. A client tells an authentication
//!   failure from a bad request by the status.
//! - `describeRepo` says `RepoNotFound`; the reference's
//!   `assertRepoAvailability` says `RepoDeactivated`, as the sync calls do
//!   here.
//! - `resolveHandle` (and `/.well-known/atproto-did`) still give the
//!   account's DID for its handle; the reference looks the handle up with
//!   `getAccount`, which leaves deactivated accounts out, and so does not.
//! - The sync calls refuse the account's own token too; the reference lets
//!   the account itself read its deactivated repo (`isUserOrAdmin`).
//!
//! Each is checked against the reference PDS run on this machine by
//! `probes/reference-deactivated.py` in the review.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use serde_json::{Value, json};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const DID: &str = "did:plc:dddddddddddddddddddddddd";
const HOST: &str = "pds.test";
const NOW: u64 = 1_800_000_000_000_000;

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x3d; 32]).unwrap()
}

fn call(address: SocketAddr, head: &str, body: &str) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "{head}Host: {HOST}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut got = Vec::new();
    stream.read_to_end(&mut got).unwrap();
    let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&got[9..12]).parse().unwrap();
    let json = serde_json::from_slice(&got[end + 4..]).unwrap_or(Value::Null);
    (status, json)
}

fn get(address: SocketAddr, target: &str) -> (u16, Value) {
    call(address, &format!("GET /xrpc/{target} HTTP/1.1\r\n"), "")
}

/// A server holding one account, `moved.test`, deactivated if asked, and
/// an access token for it.
fn start(name: &str, deactivated: bool) -> (SocketAddr, String, TempDir) {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), NOW).unwrap();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://moved.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    store
        .set_identity(DID, Some("moved.test"), &bytes, NOW)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store
        .create_app_password(&account, "phone", true, NOW)
        .unwrap();
    if deactivated {
        store.deactivate(DID, NOW + 1).unwrap();
    }
    let app = App::new(
        store,
        Config {
            hostname: HOST.into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        panic!(
            "the listener stopped: {}",
            serve(listener, app, Limits::default())
        )
    });
    let (status, session) = call(
        address,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nContent-Type: application/json\r\n",
        &json!({"identifier": "moved.test", "password": password}).to_string(),
    );
    assert_eq!(status, 200, "{session}");
    let access = session["accessJwt"].as_str().unwrap().to_owned();
    (address, access, dir)
}

fn create_record(address: SocketAddr, access: &str) -> (u16, Value) {
    let post = json!({
        "repo": DID,
        "collection": "app.bsky.feed.post",
        "record": {"$type": "app.bsky.feed.post", "text": "hi", "createdAt": "2026-12-01T00:00:00.000Z"},
    })
    .to_string();
    call(
        address,
        &format!(
            "POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nAuthorization: Bearer {access}\r\n\
             Content-Type: application/json\r\n"
        ),
        &post,
    )
}

#[test]
fn a_write_to_a_deactivated_account_is_refused_as_the_reference_refuses_it() {
    let (address, access, _dir) = start("review11-deactivated-write", true);
    let (status, json) = create_record(address, &access);
    assert_eq!(
        (status, json["error"].as_str()),
        (401, Some("AccountDeactivated")),
        "the reference refuses a write to a deactivated account with AuthRequiredError, 401"
    );
}

#[test]
fn describe_repo_of_a_deactivated_account_says_so() {
    let (address, _, _dir) = start("review11-deactivated-describe", true);
    let (status, json) = get(
        address,
        &format!("com.atproto.repo.describeRepo?repo={DID}"),
    );
    assert_eq!(
        (status, json["error"].as_str()),
        (400, Some("RepoDeactivated")),
        "{json}"
    );
}

#[test]
fn a_deactivated_account_handle_does_not_resolve_here() {
    let (address, _, _dir) = start("review11-deactivated-handle", true);
    let (status, json) = get(
        address,
        "com.atproto.identity.resolveHandle?handle=moved.test",
    );
    assert_ne!(
        (status, json["did"].as_str()),
        (200, Some(DID)),
        "the reference does not resolve a deactivated account's handle: {json}"
    );
}

#[test]
fn the_owner_may_still_read_a_deactivated_repo() {
    // The reference's `assertRepoAvailability` lets the account itself (or
    // an admin) read its repo while it is deactivated.
    let (address, access, _dir) = start("review11-deactivated-owner", true);
    let (status, json) = call(
        address,
        &format!(
            "GET /xrpc/com.atproto.sync.getLatestCommit?did={DID} HTTP/1.1\r\n\
             Authorization: Bearer {access}\r\n"
        ),
        "",
    );
    assert_eq!(status, 200, "{json}");
}

#[test]
fn the_same_account_active_answers_all_three() {
    // The control.
    let (address, access, _dir) = start("review11-deactivated-control", false);
    assert_eq!(create_record(address, &access).0, 200);
    assert_eq!(
        get(
            address,
            &format!("com.atproto.repo.describeRepo?repo={DID}")
        )
        .0,
        200
    );
    let (status, json) = get(
        address,
        "com.atproto.identity.resolveHandle?handle=moved.test",
    );
    assert_eq!((status, json["did"].as_str()), (200, Some(DID)));
}
