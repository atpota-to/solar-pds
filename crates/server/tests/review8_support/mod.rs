//! What the review7_* tests share: a stand-in service, a server with an
//! account, and requests over real connections. The same shapes as
//! `tests/proxy.rs`, with an answer that may be a closure.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../../store/tests/common/mod.rs"]
mod common;

pub use common::TempDir;
use serde_json::{Value, json};
use solarpds_repo::{Curve, SigningKey, token};
use solarpds_server::{App, Config, Limits, Outside, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const DID: &str = "did:plc:pppppppppppppppppppppppp";
pub const HOST: &str = "pds.test";
pub const APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
pub const CHAT: &str = "did:web:api.bsky.chat#bsky_chat";

pub fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x5e; 32]).unwrap()
}

/// A request as the stand-in service saw it.
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The claims of the service token the request carried.
    pub fn claims(&self) -> Value {
        let bearer = self
            .header("authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .expect("a service token");
        let parts: Vec<&str> = bearer.split('.').collect();
        assert_eq!(parts.len(), 3);
        serde_json::from_slice(&token::from_base64url(parts[1]).unwrap()).unwrap()
    }
}

pub type Answer = Arc<dyn Fn(&Seen) -> Vec<u8> + Send + Sync>;

/// A service on this machine that keeps what it is asked and answers with
/// `answer`.
pub struct Stand {
    pub address: SocketAddr,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Stand {
    pub fn start(answer: Answer) -> Stand {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let kept = kept.clone();
                let answer = answer.clone();
                std::thread::spawn(move || {
                    let request = read_request(&mut stream);
                    kept.lock().unwrap().push(request.clone());
                    let _ = stream.write_all(&answer(&request));
                });
            }
        });
        Stand { address, seen }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

fn read_request(stream: &mut TcpStream) -> Seen {
    next_request(stream).expect("a request")
}

/// The next request on a connection, or none where it has ended instead.
pub fn next_request(stream: &mut TcpStream) -> Option<Seen> {
    let mut got = Vec::new();
    let mut piece = [0u8; 4096];
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).unwrap_or(0);
        if n == 0 {
            assert!(got.is_empty(), "the request ended early");
            return None;
        }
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
    Some(Seen {
        method,
        target,
        headers,
        body,
    })
}

/// An HTTP/1.1 answer with a JSON body and a length.
pub fn json_answer(status: u16, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

/// What was asked, as JSON.
pub fn echo(seen: &Seen) -> Vec<u8> {
    let body = serde_json::to_vec(&json!({
        "method": seen.method,
        "target": seen.target,
        "body": String::from_utf8_lossy(&seen.body),
    }))
    .unwrap();
    json_answer(200, &body)
}

pub struct Server {
    pub address: SocketAddr,
    pub password: String,
    pub privileged: String,
    _dir: TempDir,
}

pub fn start(name: &str, limits: Limits, services: &[(&str, String)]) -> Server {
    start_with(name, limits, services, |_| {})
}

/// The same, on a store in which something else has been done first.
pub fn start_with(
    name: &str,
    limits: Limits,
    services: &[(&str, String)],
    first: impl FnOnce(&Store),
) -> Server {
    start_within(name, limits, services, None, first)
}

/// The same, with a stand-in for all that this server looks up elsewhere.
pub fn start_within(
    name: &str,
    limits: Limits,
    services: &[(&str, String)],
    outside: Option<Box<dyn Outside>>,
    first: impl FnOnce(&Store),
) -> Server {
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
    first(&store);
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
    if let Some(outside) = outside {
        assert!(app.set_outside(outside));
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

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn error(&self) -> (u16, String) {
        (
            self.status,
            self.json()["error"].as_str().unwrap_or_default().to_owned(),
        )
    }
}

pub fn read_reply(stream: &mut TcpStream, pending: &mut Vec<u8>, head_only: bool) -> Reply {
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

pub fn connect(server: &Server) -> TcpStream {
    let stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

/// One request on its own connection, with extra header lines.
pub fn call(server: &Server, method: &str, target: &str, extra: &str, body: &str) -> Reply {
    let mut stream = connect(server);
    write!(
        stream,
        "{method} /xrpc/{target} HTTP/1.1\r\nHost: {HOST}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    read_reply(&mut stream, &mut Vec::new(), method == "HEAD")
}

pub fn sign_in(server: &Server, password: &str) -> String {
    sign_in_as(server, "proxied.test", password)
}

pub fn sign_in_as(server: &Server, who: &str, password: &str) -> String {
    let body = json!({"identifier": who, "password": password}).to_string();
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
