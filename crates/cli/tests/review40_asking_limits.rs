//! Review of asking relays (round 40): a relay that never finishes is given up after a
//! minute, whichever part of its answer it is slow with: the handshake of TLS, the
//! head, interim answers without end, the body, chunks. That was only tried by hand
//! with one of them, and `serve --crawl`, `wake --crawl` and `request-crawl` all rely on it.
//!
//! This held when it was written, and is kept. It takes a minute, since the minute is
//! written into the program, and all of the relays are asked at once.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_testkit::run;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

/// A relay that says `first` and then `piece` every second for as long as it can. Its
/// address, without the scheme.
fn dripping(first: &'static [u8], piece: &'static [u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = stream.write_all(first);
            while stream.write_all(piece).is_ok() {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
    address
}

#[test]
fn a_relay_that_never_finishes_is_given_up_after_a_minute() {
    let relays = [
        // A record of the handshake that is said to be long, a byte at a time.
        (
            "https",
            &b"\x16\x03\x03\x3f\xff\x02\x00\x3f\xfb"[..],
            &b"\x03"[..],
        ),
        ("http", b"HTTP/1.1 200 OK\r\nx: ", b"y"),
        ("http", b"", b"HTTP/1.1 102 Processing\r\n\r\n"),
        (
            "http",
            b"HTTP/1.1 200 OK\r\ncontent-length: 100000\r\n\r\n",
            b"y",
        ),
        ("http", b"HTTP/1.1 200 OK\r\n\r\n", b"y"),
        (
            "http",
            b"HTTP/1.1 400 No\r\ntransfer-encoding: chunked\r\n\r\n",
            b"1\r\ny\r\n",
        ),
        ("http", b"", b""),
    ];
    let asking: Vec<_> = relays
        .into_iter()
        .map(|(scheme, first, piece)| {
            let relay = format!("{scheme}://{}", dripping(first, piece));
            std::thread::spawn(move || {
                let began = Instant::now();
                let asked = run::command(env!("CARGO_BIN_EXE_solarpds"))
                    .args(["request-crawl", &relay, "--hostname", "pds.test"])
                    .output()
                    .unwrap();
                let said = String::from_utf8(asked.stderr).unwrap();
                (relay, began.elapsed(), asked.status.success(), said)
            })
        })
        .collect();
    for asking in asking {
        let (relay, took, well, said) = asking.join().unwrap();
        assert!(!well, "{relay}: {said}");
        assert!(said.contains("no answer in time"), "{relay}: {said}");
        // The last of them says nothing at all, and is given thirty seconds.
        assert!(took < Duration::from_secs(80), "{relay}: {took:?}");
        println!("{took:?} {said}");
    }
}
