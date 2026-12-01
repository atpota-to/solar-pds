//! ddbe1e7 answers the review of 7933de2's third finding, that signing out
//! was undone by the refresh token from before the last refresh, by having
//! `use_refresh_token` (crates/store/src/session.rs) give a used token's
//! replacement again only while that replacement's row is still there. It
//! looks one link down the chain and no further. After two refreshes,
//! R0 -> R1 -> R2, signing out removes R2; R1 has been used, but its row
//! stays for its two hours of grace, so R0 still finds its replacement and
//! hands out a new session for it, with a fresh two-hour access token, as
//! often as it is asked, until R0's own grace ends. The Bluesky app
//! refreshes each time it starts (`resumeSession` in @atproto/api 0.32
//! forces a refresh), so two refreshes within two hours are ordinary.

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
use std::time::Duration;

const DID: &str = "did:plc:ssssssssssssssssssssssss";
const HOST: &str = "pds.test";

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x93; 32]).unwrap()
}

struct Server {
    address: SocketAddr,
    password: String,
    _dir: TempDir,
}

fn start(name: &str) -> Server {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    let now = 1_800_000_000_000_000;
    store.create_account(DID, &key(), now).unwrap();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://signout.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    store
        .set_identity(DID, Some("signout.test"), &bytes, now)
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
        password,
        _dir: dir,
    }
}

fn call(
    server: &Server,
    method: &str,
    nsid: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, Value) {
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    write!(
        stream,
        "{method} /xrpc/{nsid} HTTP/1.1\r\nHost: {HOST}\r\n{auth}Content-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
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

/// Signs in: the access and refresh tokens.
fn sign_in(server: &Server) -> (String, String) {
    let body = json!({"identifier": "signout.test", "password": server.password}).to_string();
    let (status, json) = call(
        server,
        "POST",
        "com.atproto.server.createSession",
        None,
        &body,
    );
    assert_eq!(status, 200, "{json}");
    (
        json["accessJwt"].as_str().unwrap().to_owned(),
        json["refreshJwt"].as_str().unwrap().to_owned(),
    )
}

/// Refreshes: the status, and the new access and refresh tokens if any.
fn refresh(server: &Server, token: &str) -> (u16, Option<(String, String)>) {
    let (status, json) = call(
        server,
        "POST",
        "com.atproto.server.refreshSession",
        Some(token),
        "",
    );
    let tokens = json["accessJwt"].as_str().zip(json["refreshJwt"].as_str());
    (status, tokens.map(|(a, r)| (a.to_owned(), r.to_owned())))
}

#[test]
fn the_token_from_two_refreshes_back_undoes_a_sign_out() {
    let server = start("review9-sign-out-two-back");
    let (_, r0) = sign_in(&server);
    let (status, tokens) = refresh(&server, &r0);
    assert_eq!(status, 200);
    let (_, r1) = tokens.unwrap();
    let (status, tokens) = refresh(&server, &r1);
    assert_eq!(status, 200);
    let (_, r2) = tokens.unwrap();

    // The owner signs out, with the refresh token the client holds.
    let (status, _) = call(
        &server,
        "POST",
        "com.atproto.server.deleteSession",
        Some(&r2),
        "",
    );
    assert_eq!(status, 200);
    // The two tokens of the last refresh are refused, as the fix intends.
    assert_eq!(refresh(&server, &r2).0, 400);
    assert_eq!(refresh(&server, &r1).0, 400);

    // The one before them is not.
    let (status, tokens) = refresh(&server, &r0);
    let works = tokens.as_ref().map(|(access, _)| {
        call(
            &server,
            "GET",
            "com.atproto.server.getSession",
            Some(access),
            "",
        )
        .0
    });
    assert!(
        status != 200,
        "signed out, and yet the refresh token from two refreshes back gave a \
         new session ({status}), whose access token works ({works:?})"
    );
}

#[test]
fn signing_out_with_a_used_token_leaves_its_replacement() {
    // The same gap the other way down the chain. Someone with a copy of the
    // refresh token uses it first; the owner then signs out with the token
    // the app holds, which has been used. Only that token's row is removed:
    // the replacement the copy was given stays good for its ninety days.
    // The reference does the same (its `deleteSession` removes one row).
    let server = start("review9-sign-out-forward");
    let (_, r0) = sign_in(&server);
    let (status, tokens) = refresh(&server, &r0);
    assert_eq!(status, 200);
    let (_, theirs) = tokens.unwrap();
    let (status, _) = call(
        &server,
        "POST",
        "com.atproto.server.deleteSession",
        Some(&r0),
        "",
    );
    assert_eq!(status, 200);
    let (status, _) = refresh(&server, &theirs);
    assert!(
        status != 200,
        "signed out, and yet the replacement of the token signed out with still refreshes"
    );
}
