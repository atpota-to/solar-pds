//! An answer may be preceded by any number of interim (1xx) answers, which
//! a client must read past: RFC 9110 section 15.2, "A client MUST be able
//! to parse one or more 1xx responses received prior to a final response,
//! even if the client does not expect one." `read_answer` in
//! crates/fetch/src/lib.rs returns the first 1xx as the answer, so a relay
//! that sends `100 Continue` or `103 Early Hints` before its 200 is taken to
//! have refused `request-crawl`.
//!
//! Copied from the review with one change: indexing is allowed in this file,
//! as in the crates' other tests, for the workspace's lints.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::{Read, Write};
use std::net::TcpListener;

/// A server on this machine that answers one request with `answer`, once
/// it has read the request's head and its body.
fn serve_once(answer: &'static [u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut piece = [0u8; 4096];
        loop {
            let n = stream.read(&mut piece).unwrap();
            got.extend_from_slice(&piece[..n]);
            if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&got[..end]).to_ascii_lowercase();
                let length: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .map_or(0, |v| v.trim().parse().unwrap());
                if got.len() >= end + 4 + length {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        stream.write_all(answer).unwrap();
    });
    format!("http://{address}/xrpc/com.atproto.sync.requestCrawl")
}

#[test]
fn an_interim_answer_is_read_past() {
    for interim in [
        &b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"[..],
        &b"HTTP/1.1 103 Early Hints\r\nLink: </x>; rel=preload\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"[..],
    ] {
        let url = serve_once(interim);
        let answer = solarpds_fetch::request(
            "POST",
            &url,
            &[("content-type", "application/json")],
            br#"{"hostname":"pds.test"}"#,
            &solarpds_fetch::Limits::default(),
        )
        .unwrap();
        assert_eq!(
            (answer.status, answer.body.as_slice()),
            (200, &b"ok"[..]),
            "{}",
            String::from_utf8_lossy(interim)
        );
    }
}
