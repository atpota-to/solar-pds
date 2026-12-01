//! An upload brought by another service with a service token rather than a
//! session, as Bluesky's video service brings a video once it has looked at
//! it: the app asks this server for a token for itself and for
//! `com.atproto.repo.uploadBlob`, hands it to the video service, and the
//! video service uploads with it.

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
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const DID: &str = "did:plc:vvvvvvvvvvvvvvvvvvvvvvvv";
const HOST: &str = "pds.test";
const UPLOAD: &str = "com.atproto.repo.uploadBlob";

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x71; 32]).unwrap()
}

fn other_key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x72; 32]).unwrap()
}

struct Server {
    address: SocketAddr,
    password: String,
    /// The app password's key, which a token for this server names.
    app_key: String,
    _dir: TempDir,
}

/// A server with one account, whose DID document names `doc_key`.
fn start(name: &str, doc_key: &SigningKey) -> Server {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    let now = 1_800_000_000_000_000;
    store.create_account(DID, &key(), now).unwrap();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://video.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        doc_key.public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    store
        .set_identity(DID, Some("video.test"), &bytes, now)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store
        .create_app_password(&account, "phone", false, now)
        .unwrap();
    let app_key = store.app_passwords(&account).unwrap()[0].token_key.clone();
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
        password,
        app_key,
        _dir: dir,
    }
}

/// Sends one request and returns the status and the body as JSON.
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
    let body = &got[end + 4..];
    // A blob's bytes are no JSON, and are not looked at.
    let json = serde_json::from_slice(body).unwrap_or(Value::Null);
    (status, json)
}

fn sign_in(server: &Server) -> String {
    let body = json!({"identifier": "video.test", "password": server.password}).to_string();
    let (status, json) = call(
        server,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nContent-Type: application/json\r\n",
        body.as_bytes(),
    );
    assert_eq!(status, 200, "{json}");
    json["accessJwt"].as_str().unwrap().to_owned()
}

fn upload(server: &Server, token: &str, bytes: &[u8]) -> (u16, Value) {
    call(
        server,
        &format!(
            "POST /xrpc/{UPLOAD} HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Type: video/mp4\r\n"
        ),
        bytes,
    )
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// A service token made here, in the test, with whatever claims.
fn made(claims: &Value, key: &SigningKey) -> String {
    token::sign_service(claims.to_string().as_bytes(), key)
}

#[test]
fn an_upload_with_a_token_from_get_service_auth() {
    let server = start("service-upload", &key());
    let access = sign_in(&server);
    // What the app asks for before it hands the video to the video service.
    let (status, json) = call(
        &server,
        &format!(
            "GET /xrpc/com.atproto.server.getServiceAuth?aud=did:web:{HOST}&lxm={UPLOAD}&exp={} HTTP/1.1\r\n\
             Authorization: Bearer {access}\r\n",
            now() + 30 * 60
        ),
        b"",
    );
    assert_eq!(status, 200, "{json}");
    let service_token = json["token"].as_str().unwrap().to_owned();

    // What the video service does with it, with no session of its own.
    let video: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let (status, json) = upload(&server, &service_token, &video);
    assert_eq!(status, 200, "{json}");
    assert_eq!(json["blob"]["mimeType"], json!("video/mp4"));
    assert_eq!(json["blob"]["size"], json!(video.len()));
    // It is the account's: its owner can refer to it in a record.
    let cid = json["blob"]["ref"]["$link"].as_str().unwrap().to_owned();
    let record = json!({
        "repo": DID,
        "collection": "app.bsky.feed.post",
        "record": {
            "$type": "app.bsky.feed.post",
            "text": "a video",
            "createdAt": "2026-12-01T00:00:00.000Z",
            "embed": {"$type": "app.bsky.embed.video", "video": json["blob"]},
        },
    })
    .to_string();
    let (status, json) = call(
        &server,
        &format!(
            "POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nAuthorization: Bearer {access}\r\n\
             Content-Type: application/json\r\n"
        ),
        record.as_bytes(),
    );
    assert_eq!(status, 200, "{json}");
    let (status, _) = call(
        &server,
        &format!("GET /xrpc/com.atproto.sync.getBlob?did={DID}&cid={cid} HTTP/1.1\r\n"),
        b"",
    );
    assert_eq!(status, 200);

    // The token is for uploads only: it is no session.
    let (status, json) = call(
        &server,
        &format!(
            "GET /xrpc/com.atproto.server.getSession HTTP/1.1\r\nAuthorization: Bearer {service_token}\r\n"
        ),
        b"",
    );
    assert_eq!((status, &json["error"]), (400, &json!("InvalidToken")));
    let (status, json) = call(
        &server,
        &format!(
            "POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nAuthorization: Bearer {service_token}\r\n\
             Content-Type: application/json\r\n"
        ),
        record.as_bytes(),
    );
    assert_eq!((status, &json["error"]), (400, &json!("InvalidToken")));
}

#[test]
fn service_tokens_that_are_refused() {
    let server = start("service-upload-refused", &key());
    let base = || {
        json!({
            "iat": now(),
            "iss": DID,
            "aud": format!("did:web:{HOST}"),
            "exp": now() + 60,
            "lxm": UPLOAD,
            "jti": "abc",
            "appKey": server.app_key,
        })
    };
    let with = |field: &str, value: Value| {
        let mut claims = base();
        claims[field] = value;
        claims
    };
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "for another service",
            made(&with("aud", json!("did:web:video.bsky.app")), &key()),
            "BadJwtAudience",
        ),
        (
            "for another method",
            made(&with("lxm", json!("app.bsky.feed.getTimeline")), &key()),
            "BadJwtLexiconMethod",
        ),
        (
            "expired",
            made(&with("exp", json!(now() - 1)), &key()),
            "JwtExpired",
        ),
        (
            "signed with another key",
            made(&base(), &other_key()),
            "BadJwtSignature",
        ),
        (
            "from an account not here",
            made(
                &with("iss", json!("did:plc:nnnnnnnnnnnnnnnnnnnnnnnn")),
                &key(),
            ),
            "BadJwtIss",
        ),
        (
            "naming no app password",
            made(&with("appKey", serde_json::Value::Null), &key()),
            "BadJwt",
        ),
        (
            "naming an app password that is not there",
            made(
                &with("appKey", json!("00000000000000000000000000000000")),
                &key(),
            ),
            "BadJwt",
        ),
        (
            "a signature that is not base64url",
            format!(
                "{}.{}.***",
                token::base64url(br#"{"typ":"JWT","alg":"ES256K"}"#),
                token::base64url(base().to_string().as_bytes())
            ),
            "BadJwt",
        ),
    ];
    for (what, token, error) in cases {
        let (status, json) = upload(&server, &token, b"bytes");
        assert_eq!(
            (status, json["error"].as_str()),
            (401, Some(error)),
            "{what}"
        );
    }
    // Something with no claims to read names no method, and is refused as a
    // session's token would be.
    let (status, json) = upload(&server, "a.b.c", b"bytes");
    assert_eq!(
        (status, json["error"].as_str()),
        (400, Some("InvalidToken"))
    );
    // Typed as a session's token, though signed with the account's key.
    let claims = base().to_string();
    let header = token::base64url(br#"{"typ":"at+jwt","alg":"ES256K"}"#);
    let unsigned = format!("{header}.{}", token::base64url(claims.as_bytes()));
    let signature = key().sign(unsigned.as_bytes());
    let typed = format!("{unsigned}.{}", token::base64url(&signature));
    let (status, json) = upload(&server, &typed, b"bytes");
    assert_eq!((status, json["error"].as_str()), (401, Some("BadJwt")));
    // The alg must be the key's.
    let header = token::base64url(br#"{"typ":"JWT","alg":"ES256"}"#);
    let unsigned = format!("{header}.{}", token::base64url(claims.as_bytes()));
    let signature = key().sign(unsigned.as_bytes());
    let mislabelled = format!("{unsigned}.{}", token::base64url(&signature));
    let (status, json) = upload(&server, &mislabelled, b"bytes");
    assert_eq!((status, json["error"].as_str()), (401, Some("BadJwt")));
    // And the same token, correctly made, is taken.
    let (status, json) = upload(&server, &made(&base(), &key()), b"bytes");
    assert_eq!(status, 200, "{json}");
}

#[test]
fn the_key_is_the_one_the_document_names() {
    // The document names another key than the one the store signs with, as
    // after the key was changed elsewhere: a service checking the token
    // would find that one, and so does this server.
    let server = start("service-upload-doc-key", &other_key());
    let claims = json!({
        "iat": now(),
        "iss": DID,
        "aud": format!("did:web:{HOST}"),
        "exp": now() + 60,
        "lxm": UPLOAD,
        "appKey": server.app_key,
    });
    let (status, json) = upload(&server, &made(&claims, &key()), b"bytes");
    assert_eq!(
        (status, json["error"].as_str()),
        (401, Some("BadJwtSignature"))
    );
    let (status, json) = upload(&server, &made(&claims, &other_key()), b"bytes");
    assert_eq!(status, 200, "{json}");
}
