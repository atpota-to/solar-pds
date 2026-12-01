//! Measurement only.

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
use std::time::{Duration, Instant};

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
        .set_read_timeout(Some(Duration::from_secs(600)))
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


/// A sign-in whose JSON body comes in chunks of `chunk` bytes, padded to
/// `total` bytes with spaces.
fn sign_in_chunked(server: &Server, total: usize, chunk: usize) -> Option<(u16, Value)> {
    let mut body = json!({"identifier": "chunks.test", "password": server.password}).to_string();
    while body.len() < total {
        body.insert(1, ' ');
    }
    let mut stream = TcpStream::connect(server.address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(600))).unwrap();
    write!(
        stream,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: {HOST}\r\n\
         Content-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = Vec::new();
    for piece in body.as_bytes().chunks(chunk) {
        out.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
        out.extend_from_slice(piece);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"0\r\n\r\n");
    let _ = stream.write_all(&out);
    reply(&mut stream)
}

#[test]
fn measure_tiny_chunks() {
    let server = start("review10-tmp-tiny-chunks");
    let token = sign_in(&server);
    for (total, chunk) in [(2 * 1024 * 1024, 16 * 1024), (2 * 1024 * 1024, 5), (2 * 1024 * 1024, 15)] {
        let began = Instant::now();
        let got = upload_chunked(&server, &token, total, chunk);
        eprintln!(
            "upload of {total} bytes in {chunk}-byte chunks: {:?} in {:?}",
            got.map(|(s, j)| (s, j["blob"]["size"].clone())),
            began.elapsed()
        );
    }
    for chunk in [16 * 1024, 5] {
        let began = Instant::now();
        let got = sign_in_chunked(&server, 60 * 1024, chunk);
        eprintln!(
            "sign-in of 60 KiB in {chunk}-byte chunks: {:?} in {:?}",
            got.map(|(s, _)| s),
            began.elapsed()
        );
    }
}
