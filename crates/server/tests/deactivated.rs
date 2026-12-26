//! A deactivated account over the network, as the reference shows one: its
//! repo not served, its status told, sign-in allowed, writes refused; and
//! the same account once activated again, from another connection to the
//! store, as the command line does it.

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

/// Sends one request and returns the status and the body as JSON.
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

#[test]
fn a_deactivated_account_and_activated_again() {
    let dir = TempDir::new("deactivated");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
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
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    store.deactivate(DID, NOW + 1).unwrap();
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

    // What it is, told.
    let (status, json) = get(
        address,
        &format!("com.atproto.sync.getRepoStatus?did={DID}"),
    );
    assert_eq!(status, 200);
    assert_eq!(
        json,
        json!({"did": DID, "active": false, "status": "deactivated"})
    );
    let (_, json) = get(address, "com.atproto.sync.listRepos");
    assert_eq!(json["repos"][0]["active"], json!(false));
    assert_eq!(json["repos"][0]["status"], json!("deactivated"));
    assert!(json["repos"][0]["head"].is_string());

    // Its repo, not served.
    for target in [
        format!("com.atproto.sync.getRepo?did={DID}"),
        format!("com.atproto.sync.getLatestCommit?did={DID}"),
        format!("com.atproto.sync.getRecord?did={DID}&collection=app.bsky.actor.profile&rkey=self"),
        format!("com.atproto.sync.listBlobs?did={DID}"),
        format!(
            "com.atproto.sync.getBlob?did={DID}&cid=bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"
        ),
    ] {
        let (status, json) = get(address, &target);
        assert_eq!(
            (status, json["error"].as_str()),
            (400, Some("RepoDeactivated")),
            "{target}"
        );
    }
    for target in [
        format!("com.atproto.repo.describeRepo?repo={DID}"),
        "com.atproto.repo.describeRepo?repo=moved.test".to_owned(),
        format!("com.atproto.repo.listRecords?repo={DID}&collection=app.bsky.feed.post"),
    ] {
        let (status, _) = get(address, &target);
        assert_eq!(status, 400, "{target}");
    }

    // Sign-in, which a client moving the account needs, and no writes.
    let (status, session) = call(
        address,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nContent-Type: application/json\r\n",
        &json!({"identifier": "moved.test", "password": password}).to_string(),
    );
    assert_eq!(status, 200, "{session}");
    assert_eq!(session["active"], json!(false));
    assert_eq!(session["status"], json!("deactivated"));
    let access = session["accessJwt"].as_str().unwrap();
    let post = json!({
        "repo": DID,
        "collection": "app.bsky.feed.post",
        "record": {"$type": "app.bsky.feed.post", "text": "hi", "createdAt": "2026-12-01T00:00:00.000Z"},
    })
    .to_string();
    let write_head = format!(
        "POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nAuthorization: Bearer {access}\r\n\
         Content-Type: application/json\r\n"
    );
    // Refused as the reference refuses it, as an authentication failure.
    let (status, json) = call(address, &write_head, &post);
    assert_eq!(
        (status, json["error"].as_str()),
        (401, Some("AccountDeactivated"))
    );
    // So are its settings: whoever saves them would hear that it was done, and the account
    // lives elsewhere.
    let settings = r#"{"preferences":[]}"#;
    let settings_head = write_head.replace(
        "com.atproto.repo.createRecord",
        "app.bsky.actor.putPreferences",
    );
    let (status, json) = call(address, &settings_head, settings);
    assert_eq!(
        (status, json["error"].as_str()),
        (401, Some("AccountDeactivated"))
    );

    // A token that is no good, given to a sync call, is refused, as the
    // reference refuses it, rather than taken as no token.
    let (status, json) = call(
        address,
        &format!(
            "GET /xrpc/com.atproto.sync.getLatestCommit?did={DID} HTTP/1.1\r\n\
             Authorization: Bearer not.a.token\r\n"
        ),
        "",
    );
    assert_eq!(status, 400, "{json}");
    assert_ne!(json["error"], json!("RepoDeactivated"), "{json}");

    // Activated from another connection to the store, as the command line
    // does it: served again, and written to.
    Store::open(&path).unwrap().activate(DID, NOW + 2).unwrap();
    let (_, json) = get(
        address,
        &format!("com.atproto.sync.getRepoStatus?did={DID}"),
    );
    assert_eq!(json["active"], json!(true));
    assert!(json["rev"].is_string());
    assert_eq!(json.get("status"), None);
    let (status, _) = get(address, &format!("com.atproto.sync.getRepo?did={DID}"));
    assert_eq!(status, 200);
    let (status, json) = call(address, &write_head, &post);
    assert_eq!(status, 200, "{json}");
    let (status, _) = call(address, &settings_head, settings);
    assert_eq!(status, 200);
}
