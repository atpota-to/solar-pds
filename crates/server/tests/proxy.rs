//! Requests for other services, passed on as the account: what is sent on,
//! what comes back, and what is refused. A stand-in service on this machine
//! plays the AppView and the chat service, and checks the service token
//! each request carries.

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
use solarpds_repo::{Curve, SigningKey, token};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use solarpds_testkit::run::patience;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DID: &str = "did:plc:pppppppppppppppppppppppp";
const HOST: &str = "pds.test";
const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
const CHAT: &str = "did:web:api.bsky.chat#bsky_chat";

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x5e; 32]).unwrap()
}

/// A request as the stand-in service saw it.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

type Answer = fn(&Seen) -> Vec<u8>;

/// A service on this machine that keeps what it is asked and answers with
/// `answer`.
struct Stand {
    address: SocketAddr,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Stand {
    fn start(answer: Answer) -> Stand {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let kept = kept.clone();
                std::thread::spawn(move || {
                    let request = read_request(&mut stream);
                    kept.lock().unwrap().push(request.clone());
                    let _ = stream.write_all(&answer(&request));
                });
            }
        });
        Stand { address, seen }
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

fn read_request(stream: &mut TcpStream) -> Seen {
    let mut got = Vec::new();
    let mut piece = [0u8; 4096];
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "the request ended early");
        got.extend_from_slice(&piece[..n]);
    };
    let head = String::from_utf8(got[..end].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap().split(' ');
    let method = first.next().unwrap().to_owned();
    let target = first.next().unwrap().to_owned();
    let headers: Vec<(String, String)> = lines
        .map(|l| {
            let (n, v) = l.split_once(':').unwrap();
            (n.to_ascii_lowercase(), v.trim().to_owned())
        })
        .collect();
    let length: usize = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .map_or(0, |(_, v)| v.parse().unwrap());
    let mut body = got[end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "the body was cut short");
        body.extend_from_slice(&piece[..n]);
    }
    Seen {
        method,
        target,
        headers,
        body,
    }
}

/// What the stand-in answers: a timeline for a timeline, an error for
/// `app.bsky.feed.getPostThread`, and for anything else what it was sent.
fn answer(seen: &Seen) -> Vec<u8> {
    if seen.target.starts_with("/xrpc/app.bsky.feed.getPostThread") {
        let body = br#"{"error":"NotFound","message":"Post not found"}"#;
        let mut out = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        return out;
    }
    if seen.target.starts_with("/xrpc/app.bsky.feed.getTimeline") {
        let body = br#"{"feed":[],"cursor":"abc"}"#;
        // Chunked, with headers to pass back and one not to.
        let mut out = b"HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\n\
            Atproto-Content-Labelers: did:plc:ar7c4by46qjdydhdevvrndac;redact\r\n\
            Atproto-Repo-Rev: 3lzzzzzzzzz22\r\nSet-Cookie: session=nope\r\n\
            X-Powered-By: something\r\nTransfer-Encoding: chunked\r\n\r\n"
            .to_vec();
        for part in body.chunks(10) {
            out.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
            out.extend_from_slice(part);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"0\r\n\r\n");
        return out;
    }
    let body = serde_json::to_vec(&json!({
        "method": seen.method,
        "target": seen.target,
        "body": String::from_utf8_lossy(&seen.body),
    }))
    .unwrap();
    let mut out = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(&body);
    out
}

struct Server {
    address: SocketAddr,
    password: String,
    privileged: String,
    _dir: TempDir,
}

fn start(name: &str, limits: Limits, services: &[(&str, String)]) -> Server {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    let now = 1_800_000_000_000_000;
    store.create_account(DID, &key(), now).unwrap();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://proxied.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    store
        .set_identity(DID, Some("proxied.test"), &bytes, now)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store
        .create_app_password(&account, "phone", false, now)
        .unwrap();
    let privileged = store
        .create_app_password(&account, "owner", true, now)
        .unwrap();
    let mut app = App::new(
        store,
        Config {
            hostname: HOST.into(),
        },
    )
    .unwrap();
    for (target, url) in services {
        app.set_service(target, url).unwrap();
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    Server {
        address,
        password,
        privileged,
        _dir: dir,
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    fn error(&self) -> (u16, String) {
        (
            self.status,
            self.json()["error"].as_str().unwrap_or_default().to_owned(),
        )
    }
}

fn read_reply(stream: &mut TcpStream, pending: &mut Vec<u8>, head_only: bool) -> Reply {
    let mut piece = [0u8; 65536];
    let end = loop {
        if let Some(at) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "the connection ended");
        pending.extend_from_slice(&piece[..n]);
    };
    let head = String::from_utf8(pending[..end].to_vec()).unwrap();
    pending.drain(..end + 4);
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap()[9..12].parse().unwrap();
    let headers: Vec<(String, String)> = lines
        .map(|l| {
            let (n, v) = l.split_once(": ").unwrap();
            (n.to_ascii_lowercase(), v.to_owned())
        })
        .collect();
    let length: usize = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .map_or(0, |(_, v)| v.parse().unwrap());
    let length = if head_only { 0 } else { length };
    while pending.len() < length {
        let n = stream.read(&mut piece).unwrap();
        assert!(n > 0, "the body was cut short");
        pending.extend_from_slice(&piece[..n]);
    }
    let body = pending.drain(..length).collect();
    Reply {
        status,
        headers,
        body,
    }
}

fn connect(server: &Server) -> TcpStream {
    let stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    stream
}

/// One request on its own connection, with extra header lines.
fn call(server: &Server, method: &str, target: &str, extra: &str, body: &str) -> Reply {
    let mut stream = connect(server);
    write!(
        stream,
        "{method} /xrpc/{target} HTTP/1.1\r\nHost: {HOST}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    read_reply(&mut stream, &mut Vec::new(), method == "HEAD")
}

fn sign_in(server: &Server, password: &str) -> String {
    let body = json!({"identifier": "proxied.test", "password": password}).to_string();
    let reply = call(
        server,
        "POST",
        "com.atproto.server.createSession",
        "Content-Type: application/json\r\n",
        &body,
    );
    assert_eq!(reply.status, 200);
    reply.json()["accessJwt"].as_str().unwrap().to_owned()
}

/// Checks a service token as a service would: signed with the account's
/// key, for this service and this method, for a minute.
fn check_service_token(seen: &Seen, aud: &str, lxm: &str) {
    let bearer = seen
        .header("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .expect("a service token");
    let parts: Vec<&str> = bearer.split('.').collect();
    assert_eq!(parts.len(), 3);
    let header: Value = serde_json::from_slice(&token::from_base64url(parts[0]).unwrap()).unwrap();
    assert_eq!(header, json!({"typ": "JWT", "alg": "ES256K"}));
    let claims: Value = serde_json::from_slice(&token::from_base64url(parts[1]).unwrap()).unwrap();
    assert_eq!(claims["iss"], json!(DID));
    assert_eq!(claims["aud"], json!(aud));
    assert_eq!(claims["lxm"], json!(lxm));
    let (iat, exp) = (
        claims["iat"].as_u64().unwrap(),
        claims["exp"].as_u64().unwrap(),
    );
    assert_eq!(exp - iat, 60);
    assert!(claims["jti"].as_str().is_some_and(|j| !j.is_empty()));
    let signature = token::from_base64url(parts[2]).unwrap();
    key()
        .public()
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
        .unwrap();
}

#[test]
fn a_timeline_from_the_appview() {
    let appview = Stand::start(answer);
    let server = start(
        "proxy-timeline",
        Limits::default(),
        &[(APPVIEW, appview.url())],
    );
    let access = sign_in(&server, &server.password);
    let reply = call(
        &server,
        "GET",
        "app.bsky.feed.getTimeline?limit=5&algorithm=reverse-chronological",
        &format!(
            "Authorization: Bearer {access}\r\natproto-proxy: {APPVIEW}\r\n\
             Accept-Language: en, fr;q=0.5\r\natproto-accept-labelers: did:plc:ar7c4by46qjdydhdevvrndac;redact\r\n\
             X-Atproto-Thing: kept\r\nCookie: not=passed\r\nAccept-Encoding: identity\r\n"
        ),
        "",
    );
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    assert_eq!(reply.json(), json!({"feed": [], "cursor": "abc"}));
    assert_eq!(
        reply.header("content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(
        reply.header("atproto-content-labelers"),
        Some("did:plc:ar7c4by46qjdydhdevvrndac;redact")
    );
    assert_eq!(reply.header("atproto-repo-rev"), Some("3lzzzzzzzzz22"));
    assert_eq!(reply.header("set-cookie"), None);
    assert_eq!(reply.header("x-powered-by"), None);
    assert_eq!(reply.header("access-control-allow-origin"), Some("*"));

    let seen = appview.seen();
    assert_eq!(seen.len(), 1);
    let seen = &seen[0];
    assert_eq!(seen.method, "GET");
    assert_eq!(
        seen.target,
        "/xrpc/app.bsky.feed.getTimeline?limit=5&algorithm=reverse-chronological"
    );
    check_service_token(seen, "did:web:api.bsky.app", "app.bsky.feed.getTimeline");
    assert_eq!(seen.header("accept-language"), Some("en, fr;q=0.5"));
    assert_eq!(
        seen.header("atproto-accept-labelers"),
        Some("did:plc:ar7c4by46qjdydhdevvrndac;redact")
    );
    assert_eq!(seen.header("x-atproto-thing"), Some("kept"));
    assert_eq!(seen.header("cookie"), None);
    assert_eq!(seen.header("atproto-proxy"), None);
}

#[test]
fn the_appview_by_default_and_its_errors_as_given() {
    let appview = Stand::start(answer);
    let server = start(
        "proxy-default",
        Limits::default(),
        &[(APPVIEW, appview.url())],
    );
    let access = sign_in(&server, &server.password);
    let auth = format!("Authorization: Bearer {access}\r\n");
    // No service named: app.bsky goes to the AppView.
    let reply = call(
        &server,
        "GET",
        "app.bsky.actor.getProfile?actor=a.test",
        &auth,
        "",
    );
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json()["target"],
        json!("/xrpc/app.bsky.actor.getProfile?actor=a.test")
    );
    // Its error comes back as it gave it.
    let reply = call(
        &server,
        "GET",
        "app.bsky.feed.getPostThread?uri=at://x",
        &auth,
        "",
    );
    assert_eq!(reply.error(), (400, "NotFound".into()));
    assert_eq!(reply.json()["message"], json!("Post not found"));
    // HEAD is asked as GET, so that the length is the body's.
    let reply = call(
        &server,
        "HEAD",
        "app.bsky.actor.getProfile?actor=a.test",
        &auth,
        "",
    );
    assert_eq!(reply.status, 200);
    assert!(
        reply
            .header("content-length")
            .unwrap()
            .parse::<usize>()
            .unwrap()
            > 0
    );
    assert_eq!(appview.seen().last().unwrap().method, "GET");
    // A method this server answers itself is answered here, whatever service
    // the request names.
    let reply = call(
        &server,
        "GET",
        "app.bsky.actor.getPreferences",
        &format!("{auth}atproto-proxy: {APPVIEW}\r\n"),
        "",
    );
    assert_eq!(reply.json(), json!({"preferences": []}));
    // Any other method this server does not answer goes to the AppView, as
    // in the reference.
    let reply = call(&server, "GET", "com.example.nothing.here", &auth, "");
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json()["target"],
        json!("/xrpc/com.example.nothing.here")
    );
    // A handle hosted here is resolved here, with a token or without.
    for extra in [auth.as_str(), ""] {
        let reply = call(
            &server,
            "GET",
            "com.atproto.identity.resolveHandle?handle=Proxied.Test",
            extra,
            "",
        );
        assert_eq!(reply.json(), json!({"did": DID}));
    }
    // Anyone else's is the AppView's to resolve, for a signed-in client;
    // without a token it is not found.
    let reply = call(
        &server,
        "GET",
        "com.atproto.identity.resolveHandle?handle=someone.else.test",
        "",
        "",
    );
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    // It is asked whatever service the app names.
    let reply = call(
        &server,
        "GET",
        "com.atproto.identity.resolveHandle?handle=someone.else.test",
        &format!("{auth}atproto-proxy: did:web:elsewhere.test#bsky_appview\r\n"),
        "",
    );
    assert_eq!(
        reply.json()["target"],
        json!("/xrpc/com.atproto.identity.resolveHandle?handle=someone.else.test")
    );
    // So is a record from a repo hosted elsewhere; one from here is read
    // here, by DID or by handle, with a token or without.
    let elsewhere = "com.atproto.repo.getRecord?repo=did:plc:eeeeeeeeeeeeeeeeeeeeeeee&collection=app.bsky.feed.post&rkey=3k";
    let reply = call(&server, "GET", elsewhere, &auth, "");
    assert_eq!(reply.json()["target"], json!(format!("/xrpc/{elsewhere}")));
    assert_eq!(call(&server, "GET", elsewhere, "", "").status, 400);
    for repo in [DID, "proxied.test"] {
        let here = format!(
            "com.atproto.repo.getRecord?repo={repo}&collection=app.bsky.actor.profile&rkey=self"
        );
        for extra in [auth.as_str(), ""] {
            let reply = call(&server, "GET", &here, extra, "");
            assert_eq!(
                reply.error(),
                (400, "RecordNotFound".into()),
                "{repo} {extra:?}"
            );
        }
    }
    assert_eq!(appview.seen().len(), 6);
}

#[test]
fn direct_messages_need_a_privileged_password() {
    let chat = Stand::start(answer);
    let server = start("proxy-chat", Limits::default(), &[(CHAT, chat.url())]);
    let message = json!({"convoId": "c1", "message": {"text": "hello"}}).to_string();
    let send = |access: &str| {
        call(
            &server,
            "POST",
            "chat.bsky.convo.sendMessage",
            &format!(
                "Authorization: Bearer {access}\r\natproto-proxy: {CHAT}\r\nContent-Type: application/json\r\n"
            ),
            &message,
        )
    };
    let reply = send(&sign_in(&server, &server.password));
    assert_eq!(reply.error(), (400, "InvalidToken".into()));
    assert!(chat.seen().is_empty());

    let reply = send(&sign_in(&server, &server.privileged));
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    assert_eq!(reply.json()["method"], json!("POST"));
    assert_eq!(reply.json()["body"], json!(message));
    let seen = chat.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].header("content-type"), Some("application/json"));
    check_service_token(
        &seen[0],
        "did:web:api.bsky.chat",
        "chat.bsky.convo.sendMessage",
    );
    // A name in another case is not passed on, even with a privileged
    // password: a service may read it as the name it stands for.
    let owner = sign_in(&server, &server.privileged);
    let reply = call(
        &server,
        "POST",
        "CHAT.bsky.convo.sendMessage",
        &format!(
            "Authorization: Bearer {owner}\r\natproto-proxy: {CHAT}\r\nContent-Type: application/json\r\n"
        ),
        &message,
    );
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    assert_eq!(chat.seen().len(), 1);
}

#[test]
fn direct_messages_that_name_no_service_go_to_the_chat_service() {
    let (appview, chat) = (Stand::start(answer), Stand::start(answer));
    let services = [(APPVIEW, appview.url()), (CHAT, chat.url())];
    let server = start("proxy-chat-unnamed", Limits::default(), &services);
    let list = |access: &str, named: &str| {
        let headers = format!("Authorization: Bearer {access}\r\n{named}");
        call(&server, "GET", "chat.bsky.convo.listConvos", &headers, "")
    };
    // An ordinary app password is refused as if the service had been named.
    let reply = list(&sign_in(&server, &server.password), "");
    assert_eq!(reply.error(), (400, "InvalidToken".into()));
    assert!(chat.seen().is_empty());

    let owner = sign_in(&server, &server.privileged);
    // A header with nothing in it names none.
    for named in ["", "atproto-proxy: \r\n"] {
        let reply = list(&owner, named);
        let said = String::from_utf8_lossy(&reply.body);
        assert_eq!(reply.status, 200, "{named:?}: {said}");
        let seen = chat.seen();
        let last = seen.last().unwrap();
        assert_eq!(last.target, "/xrpc/chat.bsky.convo.listConvos");
        check_service_token(last, "did:web:api.bsky.chat", "chat.bsky.convo.listConvos");
    }
    // One that is named is asked, whoever it is.
    list(&owner, &format!("atproto-proxy: {APPVIEW}\r\n"));
    assert_eq!((chat.seen().len(), appview.seen().len()), (2, 1));
}

/// A stand-in AppView with feed generators' records: one whose generator
/// is `did:web:feeds.test`, one with no generator, and none other.
fn feeds(seen: &Seen) -> Vec<u8> {
    let json = |status: &str, body: &str| {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    };
    if seen.target.starts_with("/xrpc/com.atproto.repo.getRecord") {
        if seen.target.contains("rkey=good") {
            return json(
                "200 OK",
                r#"{"uri":"at://did:plc:ffffffffffffffffffffffff/app.bsky.feed.generator/good","value":{"did":"did:web:feeds.test"}}"#,
            );
        }
        if seen.target.contains("rkey=nodid") {
            return json("200 OK", r#"{"uri":"x","value":{"displayName":"no did"}}"#);
        }
        return json(
            "400 Bad Request",
            r#"{"error":"RecordNotFound","message":"Could not locate record"}"#,
        );
    }
    answer(seen)
}

#[test]
fn a_custom_feed_goes_with_a_token_for_its_generator() {
    let appview = Stand::start(feeds);
    let server = start(
        "proxy-feeds",
        Limits::default(),
        &[(APPVIEW, appview.url())],
    );
    let access = sign_in(&server, &server.password);
    let auth = format!("Authorization: Bearer {access}\r\n");
    let feed = |rkey: &str| {
        call(
            &server,
            "GET",
            &format!(
                "app.bsky.feed.getFeed?feed=at://did:plc:ffffffffffffffffffffffff/app.bsky.feed.generator/{rkey}&limit=30"
            ),
            &auth,
            "",
        )
    };
    let reply = feed("good");
    assert_eq!(reply.status, 200);
    let seen = appview.seen();
    let lookup = seen
        .iter()
        .find(|s| s.target.starts_with("/xrpc/com.atproto.repo.getRecord"))
        .unwrap();
    assert_eq!(
        lookup.target,
        "/xrpc/com.atproto.repo.getRecord?repo=did:plc:ffffffffffffffffffffffff&collection=app.bsky.feed.generator&rkey=good"
    );
    let get_feed = seen
        .iter()
        .find(|s| s.target.starts_with("/xrpc/app.bsky.feed.getFeed"))
        .unwrap();
    check_service_token(
        get_feed,
        "did:web:feeds.test",
        "app.bsky.feed.getFeedSkeleton",
    );
    // A record that names no generator, and one the AppView does not have.
    assert_eq!(feed("nodid").error(), (400, "UnknownFeed".into()));
    assert_eq!(feed("gone").error(), (400, "RecordNotFound".into()));
    // A feed that is not a record's URI is refused before anything is asked.
    let before = appview.seen().len();
    let reply = call(
        &server,
        "GET",
        "app.bsky.feed.getFeed?feed=nonsense",
        &auth,
        "",
    );
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    assert_eq!(appview.seen().len(), before);
}

#[test]
fn what_is_refused_before_anything_is_sent() {
    let appview = Stand::start(answer);
    let server = start(
        "proxy-refused",
        Limits::default(),
        &[(APPVIEW, appview.url())],
    );
    let access = sign_in(&server, &server.password);
    let auth = format!("Authorization: Bearer {access}\r\n");
    let cases: [(&str, String, (u16, &str)); 8] = [
        // No token, or a bad one.
        (
            "app.bsky.feed.getTimeline",
            String::new(),
            (401, "AuthMissing"),
        ),
        (
            "app.bsky.feed.getTimeline",
            "Authorization: Bearer nonsense\r\n".into(),
            (400, "InvalidToken"),
        ),
        // A method about an account, which is nobody else's to hear. Said
        // with what does the work here: `own_methods.rs` has the rest.
        (
            "com.atproto.server.createAppPassword",
            format!("{auth}atproto-proxy: {APPVIEW}\r\n"),
            (501, "MethodNotImplemented"),
        ),
        // Service names of the wrong shape.
        (
            "app.bsky.feed.getTimeline",
            format!("{auth}atproto-proxy: did:web:api.bsky.app\r\n"),
            (400, "InvalidRequest"),
        ),
        (
            "app.bsky.feed.getTimeline",
            format!("{auth}atproto-proxy: #bsky_appview\r\n"),
            (400, "InvalidRequest"),
        ),
        (
            "app.bsky.feed.getTimeline",
            format!("{auth}atproto-proxy: did:web:a#b#c\r\n"),
            (400, "InvalidRequest"),
        ),
        // A service whose address this server was not given, and whose DID
        // names a place that is never asked: `proxy_found.rs` has the rest.
        (
            "app.bsky.feed.getTimeline",
            format!("{auth}atproto-proxy: did:web:elsewhere.test#bsky_appview\r\n"),
            (503, "ServiceUnavailable"),
        ),
        // Moderation tools with no moderation service named.
        (
            "tools.ozone.moderation.queryEvents",
            auth.clone(),
            (400, "InvalidRequest"),
        ),
    ];
    for (nsid, extra, want) in cases {
        let reply = call(&server, "GET", nsid, &extra, "");
        assert_eq!(
            reply.error(),
            (want.0, want.1.to_owned()),
            "{nsid} with {extra:?}"
        );
    }
    // Only GET and POST are passed on.
    let reply = call(&server, "PUT", "app.bsky.feed.getTimeline", &auth, "");
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    assert_eq!(
        reply.json()["message"],
        json!("XRPC requests only supports GET and POST")
    );
    // A body larger than allowed is not sent.
    let big = "x".repeat(150 * 1024 + 1);
    let reply = call(
        &server,
        "POST",
        "app.bsky.notification.updateSeen",
        &format!("{auth}Content-Type: application/json\r\n"),
        &big,
    );
    assert_eq!(reply.error(), (400, "InvalidRequest".into()));
    assert_eq!(
        reply.json()["message"],
        json!(format!("the body is larger than {} bytes", 150 * 1024))
    );
    assert!(appview.seen().is_empty());
}

#[test]
fn a_service_that_cannot_be_reached() {
    // A port nothing listens on.
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let server = start("proxy-unreached", Limits::default(), &[(APPVIEW, url)]);
    let access = sign_in(&server, &server.password);
    let reply = call(
        &server,
        "GET",
        "app.bsky.feed.getTimeline",
        &format!("Authorization: Bearer {access}\r\n"),
        "",
    );
    assert_eq!(reply.error(), (502, "UpstreamFailure".into()));
}

#[test]
fn passed_on_and_answered_here_on_one_connection() {
    let appview = Stand::start(answer);
    let server = start(
        "proxy-keep-alive",
        Limits::default(),
        &[(APPVIEW, appview.url())],
    );
    let access = sign_in(&server, &server.password);
    let mut stream = connect(&server);
    let mut pending = Vec::new();
    let seen_body = json!({"seenAt": "2026-12-01T00:00:00Z"}).to_string();
    write!(
        stream,
        "POST /xrpc/app.bsky.notification.updateSeen HTTP/1.1\r\nHost: {HOST}\r\n\
         Authorization: Bearer {access}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{seen_body}\
         GET /xrpc/com.atproto.server.getSession HTTP/1.1\r\nHost: {HOST}\r\n\
         Authorization: Bearer {access}\r\n\r\n",
        seen_body.len()
    )
    .unwrap();
    let first = read_reply(&mut stream, &mut pending, false);
    assert_eq!(first.status, 200);
    assert_eq!(first.json()["body"], json!(seen_body));
    let second = read_reply(&mut stream, &mut pending, false);
    assert_eq!(second.status, 200);
    assert_eq!(second.json()["did"], json!(DID));
}

#[test]
fn too_many_at_once_are_told_to_wait() {
    // A service that takes its time: the one turn is held while it thinks.
    fn slow(seen: &Seen) -> Vec<u8> {
        std::thread::sleep(Duration::from_millis(1500));
        answer(seen)
    }
    let appview = Stand::start(slow);
    let limits = Limits {
        max_proxied: 1,
        proxy_wait: Duration::from_millis(200),
        ..Limits::default()
    };
    let server = Arc::new(start("proxy-turns", limits, &[(APPVIEW, appview.url())]));
    let access = sign_in(&server, &server.password);
    let auth = format!("Authorization: Bearer {access}\r\n");
    let first = {
        let (server, auth) = (server.clone(), auth.clone());
        std::thread::spawn(move || {
            call(
                &server,
                "GET",
                "app.bsky.actor.getProfile?actor=a.test",
                &auth,
                "",
            )
            .status
        })
    };
    std::thread::sleep(Duration::from_millis(300));
    let second = call(
        &server,
        "GET",
        "app.bsky.actor.getProfile?actor=b.test",
        &auth,
        "",
    );
    assert_eq!(second.error(), (503, "ServiceUnavailable".into()));
    assert_eq!(first.join().unwrap(), 200);
    // Once it is done, the turn is free again.
    let third = call(
        &server,
        "GET",
        "app.bsky.actor.getProfile?actor=c.test",
        &auth,
        "",
    );
    assert_eq!(third.status, 200);
}

/// A service that begins an answer to one method and then sends a byte of it
/// now and then, never so late that a wait for the next one runs out. It would
/// go on for days, and there are eight turns.
#[test]
fn a_service_that_answers_a_byte_at_a_time_does_not_keep_its_turn() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            std::thread::spawn(move || {
                let request = read_request(&mut stream);
                if !request.target.contains("getTimeline") {
                    let _ = stream.write_all(&answer(&request));
                    return;
                }
                let head = "HTTP/1.1 200 OK\r\nContent-Length: 900000\r\n\r\n";
                let mut sent = stream.write_all(head.as_bytes());
                while sent.is_ok() {
                    std::thread::sleep(Duration::from_millis(100));
                    sent = stream.write_all(b" ");
                }
            });
        }
    });
    let limits = Limits {
        max_proxied: 2,
        proxy_wait: Duration::from_secs(10),
        write: Duration::from_secs(1),
        ..Limits::default()
    };
    let server = Arc::new(start("proxy-drips", limits, &[(APPVIEW, url)]));
    let access = sign_in(&server, &server.password);
    let auth = format!("Authorization: Bearer {access}\r\n");
    let slow: Vec<_> = (0..2)
        .map(|_| {
            let (server, auth) = (server.clone(), auth.clone());
            std::thread::spawn(move || {
                call(&server, "GET", "app.bsky.feed.getTimeline", &auth, "").error()
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let profile = "app.bsky.actor.getProfile?actor=a.test";
    let other = call(&server, "GET", profile, &auth, "");
    assert_eq!(other.status, 200, "both turns are held");
    for slow in slow {
        assert_eq!(slow.join().unwrap(), (504, "UpstreamTimeout".into()));
    }
}
