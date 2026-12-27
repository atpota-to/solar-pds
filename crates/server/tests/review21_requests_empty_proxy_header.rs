//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! A request whose `atproto-proxy` header is there and says nothing.
//!
//! `@atproto/api` adds the service an app is set to ask to every request that
//! has no such header yet, so an app that wants one request to go without
//! can only send the header empty. The reference takes that as no header at
//! all: the preferences are its own to answer, and the rest goes to the
//! AppView. Here an app someone signed in to with OAuth cannot read or keep
//! preferences with it, because the empty name is taken for the name of
//! another service, and is then refused for having no service in it. An app
//! password's session gets them. What is passed on is refused to both, which
//! was so before there was OAuth here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, HANDLE, Reply, Server, request, start_with};
use serde_json::json;
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::TcpListener;

/// Where a request goes that names no service.
const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
/// The header with nothing in it, and with only a space.
const EMPTY: [&str; 2] = ["atproto-proxy:\r\n", "atproto-proxy:  \r\n"];
/// The header of a body that is JSON.
const JSON: &str = "Content-Type: application/json\r\n";
/// What is asked: the preferences kept here, and a timeline from elsewhere.
const PREFERENCES: &str = "app.bsky.actor.getPreferences";
const TIMELINE: &str = "app.bsky.feed.getTimeline";

/// A stand-in for the AppView, which answers everything with a word of its
/// own.
fn appview() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 4096];
            while !got.ends_with(b"\r\n\r\n") {
                let n = stream.read(&mut piece).unwrap();
                assert!(n > 0, "the request ended early");
                got.extend_from_slice(&piece[..n]);
            }
            let body = r#"{"from":"the AppView"}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    url
}

/// A server, and two that ask it: an app someone signed in to with OAuth,
/// and a session made with an app password.
struct Both {
    server: Server,
    app: Client,
    access: String,
    bearer: String,
}

impl Both {
    fn start(name: &str) -> Both {
        let server = start_with(name, Limits::default(), &[(APPVIEW, appview())]);
        let app = Client::public(1);
        let access = app.sign_in(&server, "atproto transition:generic").access;
        let asked = json!({"identifier": HANDLE, "password": server.app_password}).to_string();
        let made = "/xrpc/com.atproto.server.createSession";
        let made = request(&server, "POST", made, JSON, &asked);
        let token = made.json()["accessJwt"].as_str().unwrap().to_owned();
        Both {
            server,
            app,
            access,
            bearer: format!("Authorization: Bearer {token}\r\n"),
        }
    }

    /// Asks a query as the OAuth app.
    fn oauth(&self, nsid: &str, headers: &str) -> Reply {
        self.app
            .call(&self.server, &self.access, "GET", nsid, headers, "")
    }

    /// Asks a query with the app password's session.
    fn password(&self, nsid: &str, headers: &str) -> Reply {
        let headers = format!("{}{headers}", self.bearer);
        request(&self.server, "GET", &format!("/xrpc/{nsid}"), &headers, "")
    }
}

#[test]
fn an_oauth_app_with_an_empty_proxy_header_has_the_preferences_kept_here() {
    let both = Both::start("review21-empty-proxy-oauth");
    for empty in EMPTY {
        let reply = both.oauth(PREFERENCES, empty);
        assert_eq!(reply.status, 200, "{empty:?}: {}", reply.text());
        assert_eq!(reply.json(), json!({"preferences": []}));
        let put = both.app.call(
            &both.server,
            &both.access,
            "POST",
            "app.bsky.actor.putPreferences",
            &format!("{empty}{JSON}"),
            r#"{"preferences":[]}"#,
        );
        assert_eq!(put.status, 200, "{empty:?}: {}", put.text());
    }
}

#[test]
fn a_request_with_an_empty_proxy_header_is_passed_on_to_the_appview() {
    let both = Both::start("review21-empty-proxy-appview");
    for empty in EMPTY {
        for reply in [both.oauth(TIMELINE, empty), both.password(TIMELINE, empty)] {
            assert_eq!(reply.status, 200, "{empty:?}: {}", reply.text());
            assert_eq!(reply.json(), json!({"from": "the AppView"}));
        }
    }
}

/// The control: what is well as it is, and is to stay so.
#[test]
fn a_proxy_header_left_out_or_with_a_name_in_it_is_read_as_it_should_be() {
    let both = Both::start("review21-empty-proxy-control");
    let kept = json!({"preferences": []});
    let named = format!("atproto-proxy: {APPVIEW}\r\n");
    for headers in ["", &named] {
        assert_eq!(both.oauth(PREFERENCES, headers).json(), kept);
        assert_eq!(both.password(PREFERENCES, headers).json(), kept);
        for reply in [
            both.oauth(TIMELINE, headers),
            both.password(TIMELINE, headers),
        ] {
            assert_eq!(reply.json(), json!({"from": "the AppView"}), "{headers:?}");
        }
    }
    // An app password's session has the preferences with an empty one too.
    for empty in EMPTY {
        assert_eq!(both.password(PREFERENCES, empty).json(), kept);
    }
    // A name with no service in it is still refused.
    for nameless in ["did:web:api.bsky.app", "did:web:api.bsky.app#", "#any"] {
        let reply = both.oauth(PREFERENCES, &format!("atproto-proxy: {nameless}\r\n"));
        assert_eq!(reply.error(), (400, "InvalidRequest".into()), "{nameless}");
    }
}
