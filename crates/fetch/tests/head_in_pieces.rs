//! An answer whose head comes a byte at a time, so that its blank line is
//! split across reads: the client searches only what is new for it, and
//! must still find it wherever it falls.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

#[test]
fn a_head_sent_a_byte_at_a_time() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_nodelay(true).unwrap();
        let mut got = Vec::new();
        let mut piece = [0u8; 1024];
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut piece).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&piece[..n]);
        }
        for byte in b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n" {
            stream.write_all(&[*byte]).unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        stream.write_all(b"hi").unwrap();
    });
    let mut opened = solarpds_fetch::open(
        "GET",
        &format!("http://{address}/"),
        &[],
        None,
        &solarpds_fetch::Limits::default(),
    )
    .unwrap();
    assert_eq!(opened.status, 200);
    let mut body = Vec::new();
    opened.body.read_to_end(&mut body).unwrap();
    assert_eq!(body, b"hi");
}
