//! c705f08 takes an upload with a service token the account signed for
//! this server and `com.atproto.repo.uploadBlob`, which any app password's
//! session can have made with `getServiceAuth`, for up to an hour. The
//! token names no app password, and nothing ties it to the session that
//! asked for it, so revoking the app password does not end it: whoever
//! held the app password goes on uploading for the rest of the hour.
//! crates/server/src/respond/procedure.rs promises that "Revoking the app
//! password ends at once every session opened with it, the access tokens'
//! as well". The reference behaves the same way (it never ties access
//! tokens to app passwords either), so this is a gap in that promise, not a
//! difference from the reference.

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

const DID: &str = "did:plc:rrrrrrrrrrrrrrrrrrrrrrrr";
const HOST: &str = "pds.test";
const UPLOAD: &str = "com.atproto.repo.uploadBlob";

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x95; 32]).unwrap()
}

struct Server {
    address: SocketAddr,
    path: PathBuf,
    password: String,
    _dir: TempDir,
}

fn start(name: &str) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let now = 1_800_000_000_000_000;
    store.create_account(DID, &key(), now).unwrap();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://revoked.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    store
        .set_identity(DID, Some("revoked.test"), &bytes, now)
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
    std::thread::spawn(move || {
        panic!(
            "the listener stopped: {}",
            serve(listener, app, Limits::default())
        )
    });
    Server {
        address,
        path,
        password,
        _dir: dir,
    }
}

fn call(server: &Server, head: &str, body: &[u8]) -> (u16, Value) {
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "{head}Host: {HOST}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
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

#[test]
fn an_upload_token_outlives_its_app_password() {
    let server = start("review9-service-token-revoke");
    let body = json!({"identifier": "revoked.test", "password": server.password}).to_string();
    let (status, json) = call(
        &server,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nContent-Type: application/json\r\n",
        body.as_bytes(),
    );
    assert_eq!(status, 200, "{json}");
    let access = json["accessJwt"].as_str().unwrap().to_owned();
    // Whoever holds the app password asks for an hour's upload token.
    let (status, json) = call(
        &server,
        &format!(
            "GET /xrpc/com.atproto.server.getServiceAuth?aud=did:web:{HOST}&lxm={UPLOAD}&exp={} HTTP/1.1\r\n\
             Authorization: Bearer {access}\r\n",
            now() + 3600
        ),
        b"",
    );
    assert_eq!(status, 200, "{json}");
    let upload_token = json["token"].as_str().unwrap().to_owned();

    // The owner revokes the app password.
    let store = Store::open_existing(&server.path).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    assert!(store.revoke_app_password(&account, "phone").unwrap());
    let (status, _) = call(
        &server,
        &format!(
            "GET /xrpc/com.atproto.server.getSession HTTP/1.1\r\nAuthorization: Bearer {access}\r\n"
        ),
        b"",
    );
    assert_eq!(status, 400, "the session's access token is refused at once");

    let (status, json) = call(
        &server,
        &format!(
            "POST /xrpc/{UPLOAD} HTTP/1.1\r\nAuthorization: Bearer {upload_token}\r\n\
             Content-Type: application/octet-stream\r\n"
        ),
        &[7u8; 100_000],
    );
    assert_ne!(
        status, 200,
        "after the app password was revoked, an upload token its session \
         asked for still uploads: {json}"
    );
}
