//! A sign-in needs no token, so anyone may send one, and its body is read
//! with the connection marked busy (`Place::busy` before `Next::Procedure`
//! in crates/server/src/serve.rs). A busy place is never given to a
//! newcomer, unlike one waiting for a request or one whose head is still
//! arriving. So a client that opens `max_connections` sign-ins and sends
//! their bodies a byte at a time shuts everyone else out, for
//! `Limits::write` at a stretch, without a token and at almost no cost.
//!
//! The second test shows there is not even that bound: the trailer section
//! of a chunked body has no limit on its length, and its lines count towards
//! the rate a body must keep up but not towards its size, so one connection
//! that keeps sending trailer lines keeps its place for as long as it likes.

// The harness each server test in ../tests begins with: a server on a fresh
// store with one account, writer.test, and one app password, "phone". It is
// a copy of the helpers in crates/server/tests/signed_in.rs.

#![allow(
    dead_code,
    unused_imports,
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
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:wwwwwwwwwwwwwwwwwwwwwwww";
const HOST: &str = "pds.test";

struct Server {
    address: SocketAddr,
    path: PathBuf,
    password: String,
    _dir: TempDir,
}

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x52; 32]).unwrap()
}

fn start(name: &str, limits: Limits) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let now = 1_800_000_000_000_000;
    store.create_account(DID, &key(), now).unwrap();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://writer.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    store
        .set_identity(DID, Some("writer.test"), &bytes, now)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store
        .create_app_password(&account, "phone", false, now)
        .unwrap();
    let app = App::new(
        store,
        Config {
            hostname: HOST.into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    Server {
        address,
        path,
        password,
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
        if self.body.is_empty() {
            return Value::Null;
        }
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
}

/// Reads one response with a length, from `pending` and then `stream`.
/// `None` if the connection ends or fails first.
fn try_read_reply(stream: &mut TcpStream, pending: &mut Vec<u8>) -> Option<Reply> {
    let mut piece = [0u8; 65536];
    let end = loop {
        if let Some(at) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => return None,
            Ok(n) => pending.extend_from_slice(&piece[..n]),
        }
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
    while pending.len() < length {
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => return None,
            Ok(n) => pending.extend_from_slice(&piece[..n]),
        }
    }
    let body = pending.drain(..length).collect();
    Some(Reply {
        status,
        headers,
        body,
    })
}

fn read_reply(stream: &mut TcpStream, pending: &mut Vec<u8>) -> Reply {
    try_read_reply(stream, pending).expect("the connection ended before a reply")
}

fn connect(server: &Server) -> TcpStream {
    let stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

fn call(
    server: &Server,
    method: &str,
    nsid: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> Reply {
    let mut stream = connect(server);
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    write!(
        stream,
        "{method} /xrpc/{nsid} HTTP/1.1\r\nHost: {HOST}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    read_reply(&mut stream, &mut Vec::new())
}

fn post(server: &Server, nsid: &str, token: Option<&str>, body: &Value) -> Reply {
    call(server, "POST", nsid, token, Some(body))
}

fn get(server: &Server, nsid_and_query: &str, token: Option<&str>) -> Reply {
    call(server, "GET", nsid_and_query, token, None)
}

fn sign_in(server: &Server) -> (String, String) {
    let reply = post(
        server,
        "com.atproto.server.createSession",
        None,
        &json!({"identifier": "writer.test", "password": server.password}),
    );
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    let body = reply.json();
    (
        body["accessJwt"].as_str().unwrap().to_owned(),
        body["refreshJwt"].as_str().unwrap().to_owned(),
    )
}

fn error_of(reply: &Reply) -> (u16, String) {
    (
        reply.status,
        reply.json()["error"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )
}

/// The head of a sign-in that will take its time over its body.
fn slow_sign_in(server: &Server, framing: &str) -> TcpStream {
    let mut stream = connect(server);
    write!(
        stream,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: {HOST}\r\n\
         Content-Type: application/json\r\n{framing}\r\n"
    )
    .unwrap();
    stream
}

/// What a newcomer is told: its status, or `None` if it was not answered
/// within a second, as when it holds a place and is waiting to be read.
fn newcomer(server: &Server) -> Option<u16> {
    let mut stream = connect(server);
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    // A refused newcomer may find the connection closed before it writes.
    let _ = write!(stream, "GET /xrpc/_health HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
    try_read_reply(&mut stream, &mut Vec::new()).map(|r| r.status)
}

#[test]
fn slow_bodies_without_a_token_shut_everyone_out() {
    let limits = Limits {
        max_connections: 2,
        write: Duration::from_secs(10),
        ..Limits::default()
    };
    let server = start("review7-slow-body", limits);
    // For comparison: two heads that are slow to arrive do not keep a
    // newcomer out. It takes the place of the one that has waited longest.
    let mut heads: Vec<TcpStream> = (0..2)
        .map(|_| {
            let mut s = connect(&server);
            s.write_all(b"POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\n")
                .unwrap();
            s
        })
        .collect();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        newcomer(&server),
        Some(200),
        "slow heads keep a newcomer out"
    );
    heads.clear();
    std::thread::sleep(Duration::from_millis(200));

    // Two sign-ins whose bodies are slow to arrive: one byte, then nothing.
    let mut bodies: Vec<TcpStream> = (0..2)
        .map(|_| {
            let mut s = slow_sign_in(&server, "Content-Length: 100\r\n");
            s.write_all(b"{").unwrap();
            s
        })
        .collect();
    std::thread::sleep(Duration::from_millis(200));
    let told = newcomer(&server);
    for s in &mut bodies {
        let _ = s.write_all(b" ");
    }
    assert_eq!(
        told,
        Some(200),
        "two slow sign-in bodies, sent by a client with no token, shut a newcomer out"
    );
}

#[test]
fn trailers_keep_a_place_for_ever() {
    let limits = Limits {
        max_connections: 1,
        write: Duration::from_secs(2),
        ..Limits::default()
    };
    let server = start("review7-trailers", limits);
    let body = json!({"identifier": "writer.test", "password": server.password}).to_string();
    let mut stream = slow_sign_in(&server, "Transfer-Encoding: chunked\r\n");
    write!(stream, "{:x}\r\n{body}\r\n0\r\n", body.len()).unwrap();
    // Time for the server to read the head and start on the body.
    std::thread::sleep(Duration::from_millis(300));
    // Trailer lines of a kilobyte, 128 at a time, a few times a second:
    // well above the rate a body must keep (64 KiB each `write`), for three
    // times as long as `write`.
    let line = format!("x-pad: {}\r\n", "a".repeat(1000));
    let began = Instant::now();
    let mut shut_out = 0;
    let mut cut_off = false;
    while began.elapsed() < Duration::from_secs(6) && !cut_off {
        for _ in 0..128 {
            if stream.write_all(line.as_bytes()).is_err() {
                cut_off = true;
                break;
            }
        }
        if newcomer(&server) == Some(503) {
            shut_out += 1;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // End the trailers: the sign-in is answered, after all of that.
    let answered = match stream.write_all(b"\r\n") {
        Ok(()) => try_read_reply(&mut stream, &mut Vec::new()).map(|r| r.status),
        Err(_) => None,
    };
    assert!(
        answered != Some(200) && shut_out <= 1,
        "a body that took {:?} of trailers was answered ({answered:?}), \
         and {shut_out} newcomers were turned away meanwhile",
        began.elapsed()
    );
}
