//! ca0e127 refuses a token that is no good on every `com.atproto.sync.*`
//! call, "as the reference has them". The reference (@atproto/pds 0.6.1)
//! checks a token only on the sync calls that take one,
//! `authorizationOrAdminTokenOptional`: getRepo, getRecord, getBlob,
//! getBlocks, getLatestCommit and listBlobs. getRepoStatus and listRepos
//! declare no auth, and the reference answers them whatever Authorization
//! header comes with them (probes/sync-auth.py, run against the reference on
//! this machine: 200 for a garbage bearer token, a refresh token, another
//! server's access token, Basic, DPoP and an unknown scheme). Solar now
//! answers each of those 400 InvalidToken.

#![allow(
    clippy::type_complexity,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use serde_json::Value;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const DID: &str = "did:plc:ssssssssssssssssssssssss";
const HOST: &str = "pds.test";
const NOW: u64 = 1_800_000_000_000_000;

fn get(address: SocketAddr, target: &str, authorization: Option<&str>) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let auth = authorization
        .map(|a| format!("Authorization: {a}\r\n"))
        .unwrap_or_default();
    write!(
        stream,
        "GET /xrpc/{target} HTTP/1.1\r\nHost: {HOST}\r\n{auth}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut got = Vec::new();
    stream.read_to_end(&mut got).unwrap();
    let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&got[9..12]).parse().unwrap();
    let json = serde_json::from_slice(&got[end + 4..]).unwrap_or(Value::Null);
    (status, json)
}

fn server(dir: &TempDir) -> SocketAddr {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5a; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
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
    address
}

const HEADERS: [&str; 4] = [
    "Bearer not.a.token",
    "Basic dXNlcjpwYXNz",
    "DPoP not.a.token",
    "Token abc",
];

#[test]
fn get_repo_status_answers_whatever_token_comes_with_it() {
    let dir = TempDir::new("review13-status-token");
    let address = server(&dir);
    for header in HEADERS {
        let (status, json) = get(
            address,
            &format!("com.atproto.sync.getRepoStatus?did={DID}"),
            Some(header),
        );
        assert_eq!(
            status, 200,
            "the reference answers getRepoStatus with {header:?}: {json}"
        );
        assert_eq!(json["active"], Value::Bool(true), "{json}");
    }
}

#[test]
fn list_repos_answers_whatever_token_comes_with_it() {
    let dir = TempDir::new("review13-list-token");
    let address = server(&dir);
    for header in HEADERS {
        let (status, json) = get(address, "com.atproto.sync.listRepos", Some(header));
        assert_eq!(
            status, 200,
            "the reference answers listRepos with {header:?}: {json}"
        );
        assert_eq!(json["repos"][0]["did"], Value::String(DID.into()), "{json}");
    }
}

#[test]
fn the_sync_calls_that_take_a_token_refuse_a_bad_one() {
    // The control, as the reference has it: getLatestCommit, which takes a
    // token, refuses one that is no good, and getRepoStatus with none is
    // answered.
    let dir = TempDir::new("review13-latest-token");
    let address = server(&dir);
    let (status, json) = get(
        address,
        &format!("com.atproto.sync.getLatestCommit?did={DID}"),
        Some("Bearer not.a.token"),
    );
    assert_eq!(status, 400, "{json}");
    assert_eq!(
        json["error"],
        Value::String("InvalidToken".into()),
        "{json}"
    );
    let (status, json) = get(
        address,
        &format!("com.atproto.sync.getRepoStatus?did={DID}"),
        None,
    );
    assert_eq!(status, 200, "{json}");
}
