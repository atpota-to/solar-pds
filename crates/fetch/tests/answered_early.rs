//! A server may answer before it has all of a request, and hang up: one that takes no body
//! of that length does. The connection breaks while the body is being sent then, and why is
//! in what has already come (RFC 9112, section 9.3: a client that sees an answer of an error
//! while it sends ought to stop sending).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_fetch::{Error, Limits, Opened, open};
use std::io::{Read, Write};
use std::net::TcpListener;

/// Longer than what the two ends of a connection keep for each other.
const LONG: u64 = 32 << 20;

/// Sends a long body to a server that reads some of it, gives this answer and hangs up.
fn sent(answer: &'static [u8]) -> Result<Opened, Error> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.read_exact(&mut [0; 64 << 10]).unwrap();
        stream.write_all(answer).unwrap();
    });
    let mut body = std::io::repeat(b'x');
    let sent = Some((&mut body as &mut dyn Read, LONG));
    let opened = open("POST", &url, &[], sent, &Limits::default());
    server.join().unwrap();
    opened
}

#[test]
fn a_refusal_that_comes_before_the_body_is_sent_is_read() {
    let answer = b"HTTP/1.1 413 Payload Too Large\r\ncontent-length: 9\r\n\r\ntoo large";
    let mut opened = sent(answer).unwrap();
    let mut said = String::new();
    opened.body.read_to_string(&mut said).unwrap();
    assert_eq!((opened.status, said.as_str()), (413, "too large"));
}

#[test]
fn nothing_else_is_taken_for_an_answer_to_what_was_not_sent() {
    let answers: [&[u8]; 3] = [
        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok",
        b"HTTP/1.1 413 Payl",
        b"",
    ];
    for answer in answers {
        let failed = sent(answer).err().map(|e| e.to_string());
        let failed = failed.unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(answer)));
        assert!(failed.contains("os error"), "{failed}");
    }
}
