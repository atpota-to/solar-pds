//! putPreferences and getPreferences, compared with the reference
//! (@atproto/pds 0.6.1, actor-store/preference/transactor.js and util.js):
//!
//! - The reference refuses any preference whose `$type` is not in the
//!   `app.bsky` namespace. Here any `$type` is kept.
//! - The reference never lets an app-password session, privileged or not,
//!   read or write `app.bsky.actor.defs#personalDetailsPref`, which holds
//!   the birth date: only a full sign-in may. Here every session is an
//!   app-password session, and every one may read and write it.
//!
//! The second may be a deliberate choice, since this server has no full
//! sign-in through which the birth date could be set otherwise. If so it is
//! worth saying so; any app the owner gives an app password to can read the
//! birth date.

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

#[test]
fn preferences_outside_the_namespace_are_refused() {
    let server = start("review7-prefs-namespace", Limits::default());
    let (access, _) = sign_in(&server);
    let put = post(
        &server,
        "app.bsky.actor.putPreferences",
        Some(&access),
        &json!({"preferences": [{"$type": "com.example.other#pref", "x": 1}]}),
    );
    assert_eq!(
        put.status, 400,
        "the reference: Some preferences are not in the app.bsky namespace"
    );
}

#[test]
fn an_app_password_does_not_see_the_birth_date() {
    let server = start("review7-prefs-birth", Limits::default());
    let (access, _) = sign_in(&server);
    let put = post(
        &server,
        "app.bsky.actor.putPreferences",
        Some(&access),
        &json!({"preferences": [{"$type": "app.bsky.actor.defs#personalDetailsPref",
                                 "birthDate": "1990-01-01T00:00:00.000Z"}]}),
    );
    let back = get(&server, "app.bsky.actor.getPreferences", Some(&access)).json();
    let seen = back.to_string().contains("1990-01-01");
    assert!(
        put.status == 400 && !seen,
        "an app-password session set the birth date ({}) and reads it back ({seen}): {back}",
        put.status
    );
}
