//! Review of `plc_directory::submit` as it is at 08e9473. `create-account --handle` throws
//! the keys of a new DID away at once when it hears `SubmitError::NotSent`, without asking
//! the directory whether it has the DID. So it must never hear that once a byte of the
//! operation has gone out.
//!
//! Here the other end stops at every kind of place: nobody listens, the connection is cut
//! before anything was read, after so many bytes of the request, after all of it, and in the
//! middle of an answer, each by closing and by a reset. Behind `https://` it is cut at the
//! first message of the handshake, or is no TLS at all.
//!
//! And only a 4xx is a refusal, as after that the keys are thrown away too, if the directory
//! does not show the DID in the next seconds. No test held that a 5xx is none, which something
//! in front of the directory may answer after it has passed the operation on.
//!
//! This holds, and is kept for that.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::{Value, from_json};
use solarpds_server::plc_directory::{SubmitError, submit};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::thread::JoinHandle;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

fn operation() -> Value {
    // Longer than what the two ends keep for each other, so that a write can fail half way.
    let long = "x".repeat(300_000);
    from_json(format!(r#"{{"type":"plc_operation","a":"{long}"}}"#).as_bytes()).unwrap()
}

/// Closes a connection so that the other end hears a reset, by leaving something unread, or
/// so that it hears the end.
fn cut(mut stream: TcpStream, reset: bool) {
    if !reset {
        let _ = stream.shutdown(Shutdown::Write);
        let _ = std::io::copy(&mut stream, &mut std::io::sink());
    }
}

/// A server for one connection that takes so many bytes, answers this and stops. What it
/// took comes back.
fn stops(takes: usize, answers: &'static str, reset: bool) -> (u16, JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let took = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut took = vec![0; takes];
        let mut n = 0;
        while n < takes {
            match stream.read(&mut took[n..]) {
                Ok(0) | Err(_) => break,
                Ok(more) => n += more,
            }
        }
        took.truncate(n);
        let _ = stream.write_all(answers.as_bytes());
        cut(stream, reset);
        took
    });
    (port, took)
}

#[test]
fn not_sent_is_said_only_where_nothing_went() {
    let operation = operation();
    let mut unknown = 0;
    let answers = [
        "",
        "HTTP/1.1 200 OK\r\ncontent-le",
        "not HTTP\r\n\r\n",
        "HTTP/1.1 200",
    ];
    for takes in [0, 1, 40, 200, 5_000, 200_000, 300_100] {
        for answer in answers {
            for reset in [false, true] {
                let (port, took) = stops(takes, answer, reset);
                let said = submit(&format!("http://127.0.0.1:{port}"), DID, &operation);
                let took = took.join().unwrap().len();
                // The connection stood, so bytes went out whether they were read or not.
                assert!(
                    matches!(said, Err(SubmitError::Unknown(_))),
                    "{took} bytes were taken, {answer:?}, reset {reset}: {said:?}"
                );
                unknown += 1;
            }
        }
    }
    assert_eq!(unknown, 56);
}

#[test]
fn not_sent_is_said_where_there_is_nobody() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let said = submit(&format!("http://127.0.0.1:{port}"), DID, &operation());
    assert!(matches!(said, Err(SubmitError::NotSent(_))), "{said:?}");
}

/// Behind `https://` all that anybody who cannot prove who it is gets to see is the first
/// message of the handshake: a kilobyte or two, and not a word of the operation.
#[test]
fn nothing_of_the_operation_goes_to_whoever_does_not_prove_who_it_is() {
    for answer in [
        "",
        "HTTP/1.1 400 no\r\n\r\n",
        "\x15\x03\x03\x00\x02\x02\x28",
    ] {
        for reset in [false, true] {
            let (port, took) = stops(200, answer, reset);
            let said = submit(&format!("https://localhost:{port}"), DID, &operation());
            let took = took.join().unwrap();
            assert!(matches!(said, Err(SubmitError::NotSent(_))), "{said:?}");
            assert_eq!(took.first(), Some(&0x16), "not a handshake");
            for word in ["POST", "plc", "xxx"] {
                assert!(!took.windows(word.len()).any(|w| w == word.as_bytes()));
            }
        }
    }
}

#[test]
fn only_a_4xx_is_a_refusal() {
    let answers = [
        "HTTP/1.1 302 Found\r\nlocation: /\r\ncontent-length: 0\r\n\r\n",
        "HTTP/1.1 500 no\r\ncontent-length: 0\r\n\r\n",
        "HTTP/1.1 502 no\r\ncontent-length: 0\r\n\r\n",
        "HTTP/1.1 503 no\r\ncontent-length: 0\r\n\r\n",
        "HTTP/1.1 504 no\r\ncontent-length: 0\r\n\r\n",
        "HTTP/1.1 599 no\r\ncontent-length: 0\r\n\r\n",
    ];
    let said = |answer| {
        let (port, took) = stops(300_000, answer, false);
        let said = submit(&format!("http://127.0.0.1:{port}"), DID, &operation());
        took.join().unwrap();
        said
    };
    for answer in answers {
        let said = said(answer);
        assert!(matches!(said, Err(SubmitError::Unknown(_))), "{said:?}");
    }
    let refused = said("HTTP/1.1 400 no\r\ncontent-length: 0\r\n\r\n");
    assert!(
        matches!(refused, Err(SubmitError::Refused(_))),
        "{refused:?}"
    );
    assert_eq!(said("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n"), Ok(()));
}
