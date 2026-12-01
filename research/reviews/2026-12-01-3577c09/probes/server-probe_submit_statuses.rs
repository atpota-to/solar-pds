//! Probe: how `plc_directory::submit` (crates/server/src/plc_directory.rs)
//! at 3577c09 takes each kind of answer from the directory, and how a
//! handshake that fails and a connection refused are taken. Drop in as
//! crates/server/tests/review15_probe_submit.rs; run with
//! `-- --nocapture`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::{Key, Map, Value};
use solarpds_server::plc_directory::{SubmitError, submit};
use std::io::{Read, Write};
use std::net::TcpListener;

const DID: &str = "did:plc:abcdefghijklmnopqrstuvwx";

fn op() -> Value {
    Value::Map(
        Map::from_entries(vec![(
            Key("type".into()),
            Value::Text("plc_operation".into()),
        )])
        .unwrap(),
    )
}

/// A directory that answers every request with `head` and an empty body.
fn answering(head: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 4096];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut piece).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&piece[..n]);
            }
            let _ = stream.write_all(head.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn kind(got: &Result<(), SubmitError>) -> &'static str {
    match got {
        Ok(()) => "taken",
        Err(SubmitError::NotSent(_)) => "NotSent",
        Err(SubmitError::Refused(_)) => "Refused",
        Err(SubmitError::Unknown(_)) => "Unknown",
    }
}

#[test]
fn statuses() {
    let cases: &[(&'static str, &str)] = &[
        ("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n", "taken"),
        ("HTTP/1.1 204 No Content\r\n\r\n", "taken"),
        (
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
            "taken",
        ),
        ("HTTP/1.1 101 Switching Protocols\r\n\r\n", "Unknown"),
        (
            "HTTP/1.1 302 Found\r\nlocation: /x\r\ncontent-length: 0\r\n\r\n",
            "Unknown",
        ),
        (
            "HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\n\r\n",
            "Refused",
        ),
        (
            "HTTP/1.1 409 Conflict\r\ncontent-length: 0\r\n\r\n",
            "Refused",
        ),
        (
            "HTTP/1.1 429 Too Many Requests\r\ncontent-length: 0\r\n\r\n",
            "Refused",
        ),
        (
            "HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n",
            "Unknown",
        ),
        (
            "HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\n\r\n",
            "Unknown",
        ),
        (
            "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n",
            "Unknown",
        ),
        (
            "HTTP/1.1 504 Gateway Timeout\r\ncontent-length: 0\r\n\r\n",
            "Unknown",
        ),
        (
            "HTTP/1.1 520 Unknown\r\ncontent-length: 0\r\n\r\n",
            "Unknown",
        ),
        ("HTTP/1.1 600 Odd\r\ncontent-length: 0\r\n\r\n", "Unknown"),
        (
            "HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nshort",
            "Unknown",
        ),
        ("garbage\r\n\r\n", "Unknown"),
    ];
    for (head, want) in cases {
        let got = submit(&answering(head), DID, &op());
        println!("{:<40} {}", head.lines().next().unwrap(), kind(&got));
        assert_eq!(kind(&got), *want, "{head:?}: {got:?}");
    }
    // Over TLS: closed at once, answered in plain HTTP, and refused.
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                drop(stream);
            }
        });
        format!("https://127.0.0.1:{port}")
    };
    let got = submit(&closed, DID, &op());
    println!("{:<40} {}", "TLS, closed at once", kind(&got));
    assert_eq!(kind(&got), "NotSent");
    let plain = answering("HTTP/1.1 400 Bad Request\r\n\r\n").replace("http:", "https:");
    let got = submit(&plain, DID, &op());
    println!("{:<40} {}", "TLS, answered in plain HTTP", kind(&got));
    assert_eq!(kind(&got), "NotSent");
    let refused = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let got = submit(&format!("https://127.0.0.1:{refused}"), DID, &op());
    println!("{:<40} {}", "TLS, connection refused", kind(&got));
    assert_eq!(kind(&got), "NotSent");
}
