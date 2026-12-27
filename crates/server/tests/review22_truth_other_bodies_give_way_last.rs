//! Review of 58add5f. A rule that holds and that no test held.
//!
//! When every place is taken, a new connection takes the place of one that
//! waits. What an app sends with an OAuth token is among the last to go
//! since 0671638, and `review21_requests_upload_gives_way_first.rs` holds
//! that for a file. The same is done for a record and for what is passed on
//! to another server, all three in `serve.rs`, and there it could be taken
//! out again without a test that fails: a post on a slow line would be cut
//! off by as many quiet connections as there are places.
//!
//! The first two tests fail with `place.app_body()` turned back into
//! `place.arriving(...)` in either. The third is the control: a body that
//! nobody has vouched for is the one that goes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::*;
use serde_json::json;
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

const PLACES: usize = 4;
/// A service that answers whatever it is asked.
const SERVICE: &str = "did:web:service.example.com#thing";

/// Answers every request with `{}`, once it has all of it.
fn service() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 4096];
            while !got.ends_with(b"}") {
                let n = stream.read(&mut piece).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&piece[..n]);
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2";
            write!(stream, "{head}\r\nConnection: close\r\n\r\n{{}}").unwrap();
        }
    });
    url
}

/// Sends the first half of a body, waits while a stranger takes as many
/// places as there are and says nothing, and sends the rest. Gives back the
/// answer's status, or how the connection ended.
fn sent_among_strangers(server: &Server, path: &str, headers: &str, body: &str) -> String {
    let mut stream = connect(server);
    let (first, rest) = body.split_at(body.len() / 2);
    let length = body.len();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {HOST}\r\n{headers}Content-Type: application/json\r\n\
         Content-Length: {length}\r\n\r\n{first}"
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let _strangers: Vec<TcpStream> = (0..PLACES).map(|_| connect(server)).collect();
    std::thread::sleep(Duration::from_millis(200));
    let sent = stream.write_all(rest.as_bytes());
    match sent.and_then(|()| stream.peek(&mut [0u8; 1])) {
        Ok(0) => "closed".into(),
        Ok(_) => read_reply(&mut stream, false).status.to_string(),
        Err(e) => format!("closed: {e}"),
    }
}

/// A server with few places, and an app signed in to it.
fn signed_in(name: &str) -> (Server, Client, String) {
    let limits = Limits {
        max_connections: PLACES,
        ..Limits::default()
    };
    let server = start_with(name, limits, &[(SERVICE, service())]);
    let app = Client::public(1);
    let access = app.sign_in(&server, "atproto transition:generic").access;
    let reply = app.call(
        &server,
        &access,
        "GET",
        "com.atproto.server.getSession",
        "",
        "",
    );
    assert_eq!(reply.status, 200, "{}", reply.text());
    (server, app, access)
}

/// The headers of a request of the app's.
fn vouched(app: &Client, access: &str, path: &str) -> String {
    let proof = app.proof("POST", &format!("{ORIGIN}{path}"), Some(access), json!({}));
    format!("Authorization: DPoP {access}\r\nDPoP: {proof}\r\n")
}

#[test]
fn an_apps_record_is_written_while_strangers_connect_and_say_nothing() {
    let (server, app, access) = signed_in("review22-truth-record");
    let path = "/xrpc/com.atproto.repo.createRecord";
    let record = json!({
        "repo": DID,
        "collection": "app.bsky.feed.post",
        "record": {
            "$type": "app.bsky.feed.post",
            "text": "from a slow line",
            "createdAt": "2026-12-22T12:00:00.000Z"
        }
    });
    let headers = vouched(&app, &access, path);
    let ended = sent_among_strangers(&server, path, &headers, &record.to_string());
    assert_eq!(ended, "200");
}

#[test]
fn what_an_app_sends_to_another_server_arrives_while_strangers_connect_and_say_nothing() {
    let (server, app, access) = signed_in("review22-truth-passed-on");
    let path = "/xrpc/com.example.thing.doIt";
    let headers = vouched(&app, &access, path) + "atproto-proxy: " + SERVICE + "\r\n";
    let body = json!({"text": "from a slow line, as well"}).to_string();
    let ended = sent_among_strangers(&server, path, &headers, &body);
    assert_eq!(ended, "200");
}

#[test]
fn a_sign_in_that_is_as_slow_goes_for_the_same_strangers() {
    let (server, _, _) = signed_in("review22-truth-sign-in");
    let path = "/xrpc/com.atproto.server.createSession";
    let body = json!({"identifier": HANDLE, "password": server.app_password}).to_string();
    let ended = sent_among_strangers(&server, path, "", &body);
    assert!(ended.starts_with("closed"), "{ended}");
}
