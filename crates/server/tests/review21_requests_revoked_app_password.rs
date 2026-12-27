//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! Shows that taking an app password away does not stop what one of its
//! sessions has under way. A request's token is checked at its head. If the
//! password is revoked while the body is still coming, the record is still
//! written, the preferences are still changed, the file is still kept and a
//! request for another service is still signed as the account. A session
//! opened with OAuth is looked for again once the body is there, and the
//! same four requests are refused: those are the controls.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{
    Client, DID, HANDLE, HOST, ORIGIN, Reply, Server, connect, read_reply, request, start,
    start_with,
};
use serde_json::json;
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const WRITE: &str = "com.atproto.repo.createRecord";
const PREFERENCES: &str = "app.bsky.actor.putPreferences";
const UPLOAD: &str = "com.atproto.repo.uploadBlob";
const MUTE: &str = "app.bsky.graph.muteActor";
const COLLECTION: &str = "com.example.note";

/// Whose session asks, and so what is ended while its body is on the way.
#[derive(Clone, Copy)]
enum By {
    AppPassword,
    Oauth,
}

/// Sends a request's head, ends the session once the server has asked for
/// the body, sends the body and gives back the answer.
fn ended_under_way(server: &Server, by: By, nsid: &str, content_type: &str, body: &str) -> Reply {
    let path = format!("/xrpc/{nsid}");
    let headers = match by {
        By::AppPassword => {
            let sign_in = json!({"identifier": HANDLE, "password": server.app_password});
            let reply = request(
                server,
                "POST",
                "/xrpc/com.atproto.server.createSession",
                "Content-Type: application/json\r\n",
                &sign_in.to_string(),
            );
            assert_eq!(reply.status, 200, "{}", reply.text());
            let token = reply.json()["accessJwt"].as_str().unwrap().to_owned();
            format!("Authorization: Bearer {token}\r\n")
        }
        By::Oauth => {
            let app = Client::public(1);
            let access = app.sign_in(server, "atproto transition:generic").access;
            // For a nonce that is good now.
            let target = "com.atproto.server.getSession";
            let reply = app.call(server, &access, "GET", target, "", "");
            assert_eq!(reply.status, 200, "{}", reply.text());
            let url = format!("{ORIGIN}{path}");
            let proof = app.proof("POST", &url, Some(&access), json!({}));
            format!("Authorization: DPoP {access}\r\nDPoP: {proof}\r\n")
        }
    };
    let mut stream = connect(server);
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{headers}Content-Type: {content_type}\r\n\
         Content-Length: {}\r\nExpect: 100-continue\r\n\r\n",
        body.len()
    )
    .unwrap();
    let mut go_on = [0u8; 25];
    stream.read_exact(&mut go_on).unwrap();
    assert_eq!(&go_on, b"HTTP/1.1 100 Continue\r\n\r\n");

    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    match by {
        By::AppPassword => assert!(store.revoke_app_password(&account, "phone").unwrap()),
        By::Oauth => {
            assert_eq!(store.end_oauth_sessions(&account).unwrap().len(), 1);
        }
    }
    // It is over: the same token opens nothing now.
    if let By::AppPassword = by {
        let target = "/xrpc/com.atproto.server.getSession";
        let reply = request(server, "GET", target, &headers, "");
        assert_eq!(reply.error(), (400, "InvalidToken".into()));
    }
    stream.write_all(body.as_bytes()).unwrap();
    read_reply(&mut stream, false)
}

fn a_record() -> String {
    json!({
        "repo": DID,
        "collection": COLLECTION,
        "record": {"$type": COLLECTION, "text": "after it was over"},
    })
    .to_string()
}

fn some_preferences() -> String {
    json!({"preferences": [{"$type": "app.bsky.actor.defs#adultContentPref", "enabled": true}]})
        .to_string()
}

fn records(server: &Server) -> usize {
    let target =
        format!("/xrpc/com.atproto.repo.listRecords?repo={DID}&collection={COLLECTION}&limit=10");
    let reply = request(server, "GET", &target, "", "");
    reply.json()["records"].as_array().unwrap().len()
}

fn record_written(by: By, name: &str) -> (Reply, usize) {
    let server = start(name);
    let reply = ended_under_way(&server, by, WRITE, "application/json", &a_record());
    let there = records(&server);
    (reply, there)
}

fn preferences_changed(by: By, name: &str) -> (Reply, bool) {
    let server = start(name);
    let reply = ended_under_way(
        &server,
        by,
        PREFERENCES,
        "application/json",
        &some_preferences(),
    );
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let changed = store.preferences(&account).unwrap().is_some();
    (reply, changed)
}

fn file_kept(by: By, name: &str) -> (Reply, u64) {
    let server = start(name);
    let reply = ended_under_way(&server, by, UPLOAD, "image/png", "a picture");
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    let kept = store.unused_blob_bytes(&account).unwrap();
    (reply, kept)
}

/// Stands in for the service everything else is passed on to, and counts
/// what comes with a token of the account's.
fn other_service() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let signed = Arc::new(AtomicUsize::new(0));
    let count = signed.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream: TcpStream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 4096];
            while !got.ends_with(b"{}") {
                match stream.read(&mut piece).unwrap() {
                    0 => break,
                    n => got.extend_from_slice(&piece[..n]),
                }
            }
            let got = String::from_utf8_lossy(&got).to_ascii_lowercase();
            if got.contains("\r\nauthorization: bearer ") {
                count.fetch_add(1, Ordering::SeqCst);
            }
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\
                  Connection: close\r\n\r\n{}",
            );
        }
    });
    (url, signed)
}

fn passed_on(by: By, name: &str) -> (Reply, usize) {
    let (url, signed) = other_service();
    let services = [("did:web:api.bsky.app#bsky_appview", url)];
    let server = start_with(name, Limits::default(), &services);
    let reply = ended_under_way(&server, by, MUTE, "application/json", "{}");
    let signed = signed.load(Ordering::SeqCst);
    (reply, signed)
}

#[test]
fn a_record_is_not_written_once_its_app_password_is_revoked() {
    let (reply, there) = record_written(By::AppPassword, "revoked-write");
    assert_eq!((reply.status, there), (400, 0), "{}", reply.text());
}

#[test]
fn preferences_are_not_changed_once_their_app_password_is_revoked() {
    let (reply, changed) = preferences_changed(By::AppPassword, "revoked-preferences");
    assert_eq!((reply.status, changed), (400, false), "{}", reply.text());
}

#[test]
fn a_file_is_not_kept_once_its_app_password_is_revoked() {
    let (reply, kept) = file_kept(By::AppPassword, "revoked-upload");
    assert_eq!((reply.status, kept), (400, 0), "{}", reply.text());
}

#[test]
fn nothing_is_signed_for_another_service_once_the_app_password_is_revoked() {
    let (reply, signed) = passed_on(By::AppPassword, "revoked-proxy");
    assert_eq!((reply.status, signed), (400, 0), "{}", reply.text());
}

#[test]
fn control_none_of_the_four_is_done_once_an_oauth_session_is_ended() {
    let (reply, there) = record_written(By::Oauth, "ended-write");
    assert_eq!((reply.status, there), (401, 0), "{}", reply.text());
    let (reply, changed) = preferences_changed(By::Oauth, "ended-preferences");
    assert_eq!((reply.status, changed), (401, false), "{}", reply.text());
    let (reply, kept) = file_kept(By::Oauth, "ended-upload");
    assert_eq!((reply.status, kept), (401, 0), "{}", reply.text());
    let (reply, signed) = passed_on(By::Oauth, "ended-proxy");
    assert_eq!((reply.status, signed), (401, 0), "{}", reply.text());
}
