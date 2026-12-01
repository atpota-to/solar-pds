//! ddbe1e7 puts a random key of the app password in each access token
//! (`appKey`) and refuses a token without it. docs/server.md says of the
//! tokens from before (schema version 7): "access tokens from before it are
//! refused, and the clients refresh them". They are refused with 400
//! `InvalidToken` (`authenticate`, crates/server/src/respond/procedure.rs),
//! and the Bluesky client library refreshes only on 401 or on 400
//! `ExpiredToken` (`fetchHandler` in @atproto/api 0.32's atp-agent.js). So
//! an app that is open when the server is upgraded keeps failing every
//! request with "Token could not be verified" until its access token runs
//! out, up to two hours, and only then refreshes.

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
use std::path::PathBuf;
use std::time::Duration;

const DID: &str = "did:plc:oooooooooooooooooooooooo";
const HOST: &str = "pds.test";

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x94; 32]).unwrap()
}

struct Server {
    address: SocketAddr,
    path: PathBuf,
    _dir: TempDir,
}

fn start(name: &str) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let now = 1_800_000_000_000_000;
    store.create_account(DID, &key(), now).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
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
    std::thread::spawn(move || {
        panic!(
            "the listener stopped: {}",
            serve(listener, app, Limits::default())
        )
    });
    Server {
        address,
        path,
        _dir: dir,
    }
}

fn get(server: &Server, nsid: &str, token: &str) -> (u16, Value) {
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "GET /xrpc/{nsid} HTTP/1.1\r\nHost: {HOST}\r\nAuthorization: Bearer {token}\r\n\
         Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut got = Vec::new();
    stream.read_to_end(&mut got).unwrap();
    let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&got[9..12]).parse().unwrap();
    (
        status,
        serde_json::from_slice(&got[end + 4..]).unwrap_or(Value::Null),
    )
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Whether @atproto/api's `fetchHandler` refreshes the session on this
/// answer: `status === 401 || isErrorResponse(res, [400], ['ExpiredToken'])`.
fn client_refreshes(status: u16, json: &Value) -> bool {
    status == 401 || (status == 400 && json["error"] == json!("ExpiredToken"))
}

#[test]
fn an_access_token_from_before_version_7_is_not_refreshed() {
    let server = start("review9-old-access-token");
    let secret = Store::open_existing(&server.path)
        .unwrap()
        .secret("session")
        .unwrap();
    // An access token as 7933de2 made them: everything but `appKey`, an
    // hour into its two hours.
    let iat = now() - 3600;
    let claims = format!(
        r#"{{"scope":"com.atproto.appPass","sub":"{DID}","aud":"did:web:{HOST}","app":"phone","iat":{iat},"exp":{}}}"#,
        iat + 7200
    );
    let old = solarpds_repo::token::sign("at+jwt", claims.as_bytes(), &secret).unwrap();
    let (status, json) = get(&server, "com.atproto.server.getSession", &old);
    assert_ne!(status, 200, "{json}");
    assert!(
        client_refreshes(status, &json),
        "an access token from before the upgrade is refused with {status} {json}, \
         which the Bluesky client library does not refresh on: the app fails \
         every request until the token runs out"
    );
}
