//! ddbe1e7 caps the lines of a chunked body that are not data at
//! `Limits::max_head`, 16 KiB, for the whole of the body
//! (`BodyReader::framing_left`, crates/server/src/serve.rs). Each chunk's
//! size line and the line end after its data count, about 8 bytes for each
//! chunk, and the cap is the same for an upload, which may be 128 MiB, as
//! for a sign-in. So an upload sent in 16 KiB chunks is cut off after
//! 32 MiB, and one in 32 KiB chunks, which is what Go's `net/http` sends
//! for a body whose length it does not know, after 64 MiB: the connection
//! ends with no answer. Before ddbe1e7 both were taken, and the reference
//! (Node's HTTP parser) takes any number of chunks.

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

const DID: &str = "did:plc:cccccccccccccccccccccccc";
const HOST: &str = "pds.test";

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x91; 32]).unwrap()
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
        r##"{{"id":"{DID}","alsoKnownAs":["at://chunks.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    assert!(
        solarpds_drisl::from_json(doc.as_bytes())
            .unwrap()
            .encode(&mut bytes)
    );
    store
        .set_identity(DID, Some("chunks.test"), &bytes, now)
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

/// The status and JSON body of what came back, if anything did.
fn reply(stream: &mut TcpStream) -> Option<(u16, Value)> {
    let mut got = Vec::new();
    let _ = stream.read_to_end(&mut got);
    let end = got.windows(4).position(|w| w == b"\r\n\r\n")?;
    let status = String::from_utf8_lossy(&got[9..12]).parse().ok()?;
    Some((
        status,
        serde_json::from_slice(&got[end + 4..]).unwrap_or(Value::Null),
    ))
}

fn sign_in(server: &Server) -> String {
    let body = json!({"identifier": "chunks.test", "password": server.password}).to_string();
    let mut stream = TcpStream::connect(server.address).unwrap();
    write!(
        stream,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: {HOST}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let (status, json) = reply(&mut stream).unwrap();
    assert_eq!(status, 200, "{json}");
    json["accessJwt"].as_str().unwrap().to_owned()
}

/// Uploads `total` bytes in chunks of `chunk` bytes, as a client that does
/// not know the length up front sends them. `None` if no answer came.
fn upload_chunked(
    server: &Server,
    token: &str,
    total: usize,
    chunk: usize,
) -> Option<(u16, Value)> {
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    write!(
        stream,
        "POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: {HOST}\r\n\
         Authorization: Bearer {token}\r\nContent-Type: video/mp4\r\n\
         Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let data: Vec<u8> = (0..chunk).map(|i| (i % 251) as u8).collect();
    let mut out = Vec::with_capacity(chunk + 16);
    let mut sent = 0;
    while sent < total {
        let n = chunk.min(total - sent);
        out.clear();
        out.extend_from_slice(format!("{n:x}\r\n").as_bytes());
        out.extend_from_slice(&data[..n]);
        out.extend_from_slice(b"\r\n");
        // A server that gave up stops reading: what it said, if anything,
        // is read below.
        if stream.write_all(&out).is_err() {
            break;
        }
        sent += n;
    }
    let _ = stream.write_all(b"0\r\n\r\n");
    reply(&mut stream)
}

#[test]
fn a_forty_mebibyte_upload_in_sixteen_kibibyte_chunks() {
    let server = start("review9-chunked-16k");
    let token = sign_in(&server);
    let total = 40 * 1024 * 1024;
    let got = upload_chunked(&server, &token, total, 16 * 1024);
    assert!(
        matches!(&got, Some((200, json)) if json["blob"]["size"] == json!(total)),
        "a 40 MiB upload in 16 KiB chunks (2560 chunks, about 20 KiB of size \
         lines and line ends) was not taken: {got:?}"
    );
}

#[test]
fn a_seventy_mebibyte_upload_in_go_sized_chunks() {
    let server = start("review9-chunked-32k");
    let token = sign_in(&server);
    let total = 70 * 1024 * 1024;
    let got = upload_chunked(&server, &token, total, 32 * 1024);
    assert!(
        matches!(&got, Some((200, json)) if json["blob"]["size"] == json!(total)),
        "a 70 MiB upload in 32 KiB chunks, as Go's net/http sends a body of \
         unknown length, was not taken: {got:?}"
    );
}

#[test]
fn the_same_chunks_are_fine_below_the_cap() {
    // A control: 16 KiB chunks for 24 MiB, 1536 chunks, about 12 KiB of
    // framing, are taken. What fails above is the count of chunks alone.
    let server = start("review9-chunked-control");
    let token = sign_in(&server);
    let total = 24 * 1024 * 1024;
    let got = upload_chunked(&server, &token, total, 16 * 1024);
    assert!(
        matches!(&got, Some((200, json)) if json["blob"]["size"] == json!(total)),
        "{got:?}"
    );
}
