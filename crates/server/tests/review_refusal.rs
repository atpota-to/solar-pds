//! Review: when every place for a long answer is taken, a request for a
//! large blob is refused with 503 and `connection: close`, and then the
//! connection is kept open and the next request on it is answered.
//!
//! In `serve.rs` the `Body::Blob` arm does `send_refusal(...)?; continue;`,
//! which skips the `if !keep_alive { close_gently(..); return }` at the end
//! of the loop. The export arm in the same match falls through and closes.
//!
//! Changed from the reviewer's after it failed under emulation on 64-bit
//! ARM: each blob's target is hashed before any connection is made, and the
//! stall limit is a minute. Hashing 20 MB in a debug build under QEMU took
//! longer than the one second a stalled export keeps its place for, so the
//! newcomer took the place and got its blob.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::{Repo, TempDir};
use solarpds_drisl::Cid;
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::{ImportOptions, Store};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
const LATEST: &str = "/xrpc/com.atproto.sync.getLatestCommit?did=did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

struct Server {
    address: SocketAddr,
    _dir: TempDir,
}

fn start_with_blobs(name: &str, blobs: &[(Vec<u8>, &str)], limits: Limits) -> Server {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let repo = Repo::build_with_blobs(DID, 20, 41, blobs);
    let mut store = Store::open(&path).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    for (bytes, _) in blobs {
        store.add_blob(&account, &mut &bytes[..]).unwrap();
    }
    let app = App::new(
        store,
        Config {
            hostname: "pds.test".into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    Server { address, _dir: dir }
}

fn connect(server: &Server) -> TcpStream {
    let stream = TcpStream::connect(server.address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

fn connect_reluctantly(server: &Server) -> TcpStream {
    use socket2::{Domain, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(16 * 1024).unwrap();
    socket.connect(&server.address.into()).unwrap();
    socket.into()
}

fn blob_target(bytes: &[u8]) -> String {
    format!(
        "/xrpc/com.atproto.sync.getBlob?did={DID}&cid={}",
        Cid::of_raw(bytes)
    )
}

/// Reads one response with a content-length body; returns the status, the
/// `connection` header and the body.
fn read_reply(stream: &mut TcpStream, pending: &mut Vec<u8>) -> Option<(u16, Option<String>)> {
    let mut piece = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => return None,
            Ok(n) => pending.extend_from_slice(&piece[..n]),
        }
    };
    let head = String::from_utf8(pending[..head_end].to_vec()).unwrap();
    pending.drain(..head_end + 4);
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut length = 0usize;
    let mut connection = None;
    for line in lines {
        let (name, value) = line.split_once(": ").unwrap();
        if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().unwrap();
        }
        if name.eq_ignore_ascii_case("connection") {
            connection = Some(value.to_owned());
        }
    }
    while pending.len() < length {
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => break,
            Ok(n) => pending.extend_from_slice(&piece[..n]),
        }
    }
    pending.drain(..length.min(pending.len()));
    Some((status, connection))
}

/// Whether the server has closed the connection: the next read finds its
/// end. Five seconds of silence is not the connection closing.
fn closed(stream: &mut TcpStream) -> bool {
    let mut byte = [0u8; 1];
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    match stream.read(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => matches!(
            e.kind(),
            ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
        ),
    }
}

/// Holds the only place for a long answer with a reader that reads nothing.
fn hold_the_only_place(server: &Server, target: &str) -> TcpStream {
    let mut stalled = connect_reluctantly(server);
    write!(stalled, "GET {target} HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    stalled
}

#[test]
fn a_refused_blob_with_connection_close_closes_the_connection() {
    let large = vec![3u8; 20_000_000];
    let limits = Limits {
        max_streams: 1,
        stall: Duration::from_secs(60),
        ..Limits::default()
    };
    let server = start_with_blobs(
        "review-refusal-close",
        &[(large.clone(), "image/jpeg")],
        limits,
    );
    let target = blob_target(&large);
    let _stalled = hold_the_only_place(&server, &target);

    let mut stream = connect(&server);
    let mut pending = Vec::new();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let (status, connection) = read_reply(&mut stream, &mut pending).unwrap();
    assert_eq!(status, 503);
    assert_eq!(connection.as_deref(), Some("close"));
    assert!(pending.is_empty());
    assert!(
        closed(&mut stream),
        "the server said `connection: close` and kept the connection open"
    );
}

#[test]
fn nothing_is_answered_after_a_refusal_that_said_close() {
    let large = vec![4u8; 20_000_000];
    let limits = Limits {
        max_streams: 1,
        stall: Duration::from_secs(60),
        ..Limits::default()
    };
    let server = start_with_blobs(
        "review-refusal-pipeline",
        &[(large.clone(), "image/jpeg")],
        limits,
    );
    let target = blob_target(&large);
    let _stalled = hold_the_only_place(&server, &target);

    let mut stream = connect(&server);
    let mut pending = Vec::new();
    // Two requests sent at once; the first asks for the connection to end.
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\nGET {LATEST} HTTP/1.1\r\nHost: a\r\n\r\n"
    )
    .unwrap();
    let (status, _) = read_reply(&mut stream, &mut pending).unwrap();
    assert_eq!(status, 503);
    let second = read_reply(&mut stream, &mut pending);
    assert_eq!(
        second, None,
        "a request after one that said `Connection: close` was answered"
    );
}

/// An HTTP/1.0 request without keep-alive: the same.
#[test]
fn an_http10_refusal_closes_the_connection() {
    let large = vec![5u8; 20_000_000];
    let limits = Limits {
        max_streams: 1,
        stall: Duration::from_secs(60),
        ..Limits::default()
    };
    let server = start_with_blobs(
        "review-refusal-http10",
        &[(large.clone(), "image/jpeg")],
        limits,
    );
    let target = blob_target(&large);
    let _stalled = hold_the_only_place(&server, &target);

    let mut stream = connect(&server);
    let mut pending = Vec::new();
    write!(stream, "GET {target} HTTP/1.0\r\n\r\n").unwrap();
    let (status, _) = read_reply(&mut stream, &mut pending).unwrap();
    assert_eq!(status, 503);
    assert!(
        closed(&mut stream),
        "an HTTP/1.0 connection was kept open after its answer"
    );
}
