//! Review of what is never passed on: thousands of requests for account methods,
//! their names damaged in every way that a service might still read past, sent
//! in every framing there is, by an app password's session, by an OAuth app that
//! may ask anything, by nobody and by a token that is no good, for every service
//! and none. None reaches another service, and a password in one is seen
//! nowhere. The connection is still good for what may be passed on.
//!
//! Every other service there is, is a stand-in on this machine that keeps all of
//! what it was sent.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, HANDLE, HOST, ORIGIN, Server, connect, read_reply, request};
use serde_json::json;
use solarpds_server::Limits;
use solarpds_testkit::Rng;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// What must be seen nowhere else.
const SECRET: &str = "the-password-itself";

/// The services, each of which is the stand-in.
const SERVICES: [&str; 5] = [
    "did:web:api.bsky.app#bsky_appview",
    "did:web:api.bsky.app#bsky_notif",
    "did:web:api.bsky.chat#bsky_chat",
    "did:plc:ar7c4by46qjdydhdevvrndac#atproto_labeler",
    "did:web:service.example.com#any",
];

/// Those that may go on, by the documents.
const LOOKED_UP: [&str; 8] = [
    "com.atproto.identity.resolveHandle",
    "com.atproto.repo.getRecord",
    "com.atproto.identity.refreshIdentity",
    "com.atproto.identity.resolveDid",
    "com.atproto.identity.resolveIdentity",
    "com.atproto.sync.getHostStatus",
    "com.atproto.sync.listHosts",
    "com.atproto.sync.listReposByCollection",
];

/// Account methods, and the look-ups, whose names are damaged.
const NAMES: [&str; 16] = [
    "com.atproto.server.deleteAccount",
    "com.atproto.server.createAccount",
    "com.atproto.server.resetPassword",
    "com.atproto.server.updateEmail",
    "com.atproto.server.createSession",
    "com.atproto.server.refreshSession",
    "com.atproto.server.confirmEmail",
    "com.atproto.admin.updateAccountPassword",
    "com.atproto.admin.updateAccountEmail",
    "com.atproto.identity.signPlcOperation",
    "com.atproto.identity.submitPlcOperation",
    "com.atproto.repo.importRepo",
    "com.atproto.sync.requestCrawl",
    "com.atproto.identity.resolveDid",
    "com.atproto.sync.listHosts",
    "com.atproto.repo.applyWrites",
];

/// A server whose other services are all the stand-in, and where to hear the
/// whole of each request that is sent to that.
fn start(name: &str) -> (Server, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (told, heard) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(20)))
                .unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 4096];
            let whole = loop {
                if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&got[..at]).to_ascii_lowercase();
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .map_or(0, |n| n.trim().parse::<usize>().unwrap());
                    if got.len() >= at + 4 + length {
                        break got;
                    }
                }
                let n = stream.read(&mut piece).unwrap();
                assert!(n > 0, "the request ended early");
                got.extend_from_slice(&piece[..n]);
            };
            told.send(String::from_utf8_lossy(&whole).into_owned())
                .unwrap();
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\
                  Connection: close\r\n\r\n{}",
            );
        }
    });
    let services = SERVICES.map(|service| (service, url.clone()));
    let server = oauth_support::start_with(name, Limits::default(), &services);
    (server, heard)
}

/// The header of a session that an app password opened.
fn signed_in(server: &Server) -> String {
    let reply = request(
        server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        "Content-Type: application/json\r\n",
        &json!({"identifier": HANDLE, "password": server.app_password}).to_string(),
    );
    let token = reply.json()["accessJwt"].as_str().unwrap().to_owned();
    format!("Authorization: Bearer {token}\r\n")
}

/// A name, damaged as a careless or a sly client might write it.
fn damaged(rng: &mut Rng, name: &str) -> String {
    let mut name = name.to_owned();
    for _ in 0..rng.index(3) {
        let at = rng.index(name.len());
        match rng.below(12) {
            0 => name = name.to_ascii_uppercase(),
            1 => {
                name = name
                    .chars()
                    .map(|c| {
                        if rng.chance(1, 3) {
                            c.to_ascii_uppercase()
                        } else {
                            c
                        }
                    })
                    .collect();
            }
            2 if name.is_char_boundary(at) => {
                let c = name.as_bytes()[at];
                name.replace_range(at..=at, &format!("%{c:02X}"));
            }
            3 => name.push('/'),
            4 => name.push_str("?x=com.atproto.sync.listHosts"),
            5 => name.insert(0, '/'),
            6 => name = format!("./{name}"),
            7 => name = format!("app.bsky.feed.getTimeline/../{name}"),
            8 => name.push_str("%00"),
            9 => name.push('.'),
            10 => name = name.replacen("com.", "com..", 1),
            _ => name.push_str("#com.atproto.sync.listHosts"),
        }
        if !name.is_ascii() || name.contains('%') {
            break;
        }
    }
    name
}

/// Checks what the stand-in heard, and says how much there was.
fn nothing_of_an_account(heard: &Receiver<String>) -> usize {
    let mut all = 0;
    for sent in heard.try_iter() {
        all += 1;
        let first = sent.lines().next().unwrap();
        let path = first.split(' ').nth(1).unwrap();
        let name = path.strip_prefix("/xrpc/").unwrap();
        let name = name.split('?').next().unwrap();
        let lower = name.to_ascii_lowercase();
        let ours = ["server", "admin", "repo", "sync", "identity"]
            .iter()
            .any(|group| lower.contains(&format!("com.atproto.{group}")));
        assert!(!ours || LOOKED_UP.contains(&name), "{sent}");
        if !LOOKED_UP.contains(&name) {
            assert!(!sent.contains(SECRET), "{sent}");
        }
    }
    all
}

#[test]
fn no_name_and_no_framing_gets_an_account_call_to_another_service() {
    let (server, heard) = start("review40-never-passed-on");
    let token = signed_in(&server);
    let client = Client::public(7);
    let scope = "atproto transition:generic rpc:*?aud=did:web:api.bsky.app%23bsky_appview \
                 rpc:*?aud=did:web:service.example.com%23any";
    let access = client.sign_in(&server, scope).access;
    // The nonce comes with the first answer.
    client.call(
        &server,
        &access,
        "GET",
        "com.atproto.server.getSession",
        "",
        "",
    );
    let seed = std::env::var("REVIEW40_SEED").map_or(1, |s| s.parse().unwrap());
    let mut rng = Rng::new(seed);
    let body = json!({"did": "did:plc:x", "password": SECRET, "token": SECRET, "email": SECRET})
        .to_string();
    let mut went_on = 0;
    for round in 0..3000 {
        let name = NAMES[rng.index(NAMES.len())];
        let name = damaged(&mut rng, name);
        let method = ["POST", "GET", "HEAD", "PUT", "DELETE", "PATCH", "post"][rng.index(7)];
        let method = if rng.chance(1, 2) { "POST" } else { method };
        let mut path = format!("/xrpc/{name}");
        if rng.chance(1, 4) && !path.contains('?') {
            path.push_str(&format!("?password={SECRET}&token={SECRET}"));
        }
        let mut target = path.clone();
        if rng.chance(1, 20) {
            target = format!("{ORIGIN}{path}");
        }
        let mut headers = String::new();
        if rng.chance(2, 3) {
            let service = SERVICES[rng.index(SERVICES.len())];
            headers.push_str(&format!("atproto-proxy: {service}\r\n"));
        }
        let who = rng.below(4);
        match who {
            0 => {}
            1 => headers.push_str("Authorization: Bearer nonsense\r\n"),
            2 => headers.push_str(&token),
            _ => {
                let url = format!("{ORIGIN}{}", path.split('?').next().unwrap());
                let proof = client.proof(method, &url, Some(&access), json!({}));
                headers.push_str(&format!(
                    "Authorization: DPoP {access}\r\nDPoP: {proof}\r\n"
                ));
            }
        }
        headers.push_str("Content-Type: application/json\r\n");
        let expect = rng.chance(1, 5);
        if expect {
            headers.push_str("Expect: 100-continue\r\n");
        }
        let framed = match rng.below(3) {
            0 => {
                headers.push_str("Transfer-Encoding: chunked\r\n");
                format!("{:x}\r\n{body}\r\n0\r\n\r\n", body.len())
            }
            1 => {
                headers.push_str(&format!("Content-Length: {}\r\n", body.len()));
                body.clone()
            }
            _ => String::new(),
        };
        let mut stream = connect(&server);
        // After another request on the same connection, or as the first.
        if rng.chance(1, 3) {
            write!(stream, "GET /xrpc/_health HTTP/1.1\r\nHost: {HOST}\r\n\r\n").unwrap();
            assert_eq!(read_reply(&mut stream, false).status, 200);
        }
        let head = format!("{method} {target} HTTP/1.1\r\nHost: {HOST}\r\n{headers}\r\n");
        // The body with the head, or none at all where the client waits.
        let sent = if expect { head } else { head + &framed };
        stream.write_all(sent.as_bytes()).unwrap();
        let mut got = [0u8; 12];
        stream.read_exact(&mut got).unwrap();
        let status = String::from_utf8_lossy(&got[9..12]).into_owned();
        let what = format!("round {round}: {method} {target} for {who}: {status}");
        let is_look_up = LOOKED_UP.contains(&name.split('?').next().unwrap());
        // Signing in and refreshing are answered here, and wait for the body.
        assert!(
            status == "501"
                || is_look_up
                || matches!(&*status, "100" | "400" | "401" | "403" | "404" | "405"),
            "{what}"
        );
        drop(stream);
        went_on += nothing_of_an_account(&heard);
    }
    std::thread::sleep(Duration::from_secs(1));
    went_on += nothing_of_an_account(&heard);
    // The look-ups among them did go on, so the stand-in hears what is sent.
    assert!(went_on > 20, "{went_on}");
}

/// What is refused on a connection leaves it good for the next request, which
/// may be one that is passed on, unless there was a body: nobody has read that.
#[test]
fn a_refusal_and_what_is_passed_on_share_a_connection() {
    let (server, heard) = start("review40-one-connection");
    let token = signed_in(&server);
    let mut stream = connect(&server);
    for _ in 0..3 {
        // One after the other: `read_reply` keeps nothing of what comes after the
        // answer it reads, and two answers can come in one piece.
        for (method, status) in [
            ("com.atproto.server.getAccountInviteCodes", 501),
            ("app.bsky.feed.getTimeline", 200),
        ] {
            write!(
                stream,
                "GET /xrpc/{method} HTTP/1.1\r\nHost: {HOST}\r\n{token}\r\n"
            )
            .unwrap();
            assert_eq!(read_reply(&mut stream, false).status, status);
        }
        let sent = heard.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(sent.starts_with("GET /xrpc/app.bsky.feed.getTimeline HTTP/1.1"));
    }
    let next = format!("GET /xrpc/app.bsky.feed.getTimeline?password={SECRET} HTTP/1.1\r\n\r\n");
    write!(
        stream,
        "POST /xrpc/com.atproto.server.deleteAccount HTTP/1.1\r\nHost: {HOST}\r\n{token}\
         Content-Length: {}\r\n\r\n{next}",
        next.len()
    )
    .unwrap();
    let reply = read_reply(&mut stream, false);
    assert_eq!(reply.status, 501);
    assert_eq!(reply.header("connection"), Some("close"));
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest);
    assert!(rest.is_empty());
    assert_eq!(heard.try_iter().count(), 0);
}
