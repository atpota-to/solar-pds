//! Review of `plc_directory::find` as it is at 08e9473, which `create-account --handle` goes
//! by when it keeps the keys of a new DID or throws them away. Four of its rules were held
//! by no test: that an empty list means that the DID is not there, that a DID that was ended
//! is not taken for one that is not there, that what comes back is checked, and that a
//! directory which answers a byte at a time does not keep it for ever.
//!
//! This holds, and is kept for that.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::{Value, to_json};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::plc_directory::find;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

/// What a directory that answers so, once, comes to.
fn answered(did: &str, status: &str, body: Vec<u8>) -> Result<Option<State>, String> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let status = status.to_owned();
    let answers = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut asked = BufReader::new(&stream);
        let mut line = String::new();
        while asked.read_line(&mut line).unwrap() > 2 {
            line.clear();
        }
        let head = format!(
            "HTTP/1.1 {status}\r\ncontent-length: {}\r\n\r\n",
            body.len()
        );
        (&stream)
            .write_all(&[head.as_bytes(), &body].concat())
            .unwrap();
    });
    let found = find(&url, did);
    answers.join().unwrap();
    found
}

fn json(ops: &[Value]) -> Vec<u8> {
    let (mut bytes, mut out) = (Vec::new(), Vec::new());
    assert!(Value::Array(ops.to_vec()).encode(&mut bytes));
    to_json(&bytes, &mut out).unwrap();
    out
}

fn key(byte: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[byte; 32]).unwrap()
}

fn state(handle: &str) -> State {
    let keys = vec![key(1).public().to_did_key()];
    State::new(keys, &key(2).public(), handle, "https://pds.example.com")
}

#[test]
fn what_is_there_and_what_is_not_are_told_apart() {
    let ours = state("me.example.com");
    let op = plc::sign(&ours.operation(None), &key(1)).unwrap();
    let did = plc::did_for_genesis(&op).unwrap();
    let ok = "200 OK";

    assert_eq!(
        answered(&did, ok, json(std::slice::from_ref(&op))),
        Ok(Some(ours))
    );
    assert_eq!(answered(&did, ok, b"[]".to_vec()), Ok(None));
    assert_eq!(answered(&did, "404 Not Found", b"{}".to_vec()), Ok(None));

    // It is there no more, and that is another thing than never having been.
    let ended = plc::sign(&plc::tombstone(&plc::cid(&op).unwrap()), &key(1)).unwrap();
    let said = answered(&did, ok, json(&[op.clone(), ended]));
    assert!(
        said.as_ref().is_err_and(|e| e.contains("tombstoned")),
        "{said:?}"
    );

    // Another DID's, one that somebody else signed, and one with its beginning left out.
    let theirs = plc::sign(&state("you.example.com").operation(None), &key(1)).unwrap();
    let after = state("new.example.com").operation(plc::cid(&op).as_ref());
    let forged = plc::sign(&after, &key(3)).unwrap();
    let next = plc::sign(&after, &key(1)).unwrap();
    for ops in [vec![theirs], vec![op.clone(), forged], vec![next.clone()]] {
        let said = answered(&did, ok, json(&ops));
        assert!(said.is_err(), "{said:?}");
    }
    let said = answered(&did, ok, json(&[op, next])).unwrap().unwrap();
    assert_eq!(said.handle(), Some("new.example.com"));

    // No answer to the question, whatever is in it.
    for status in [
        "500 no",
        "302 Found",
        "410 Gone",
        "403 no",
        "204 No Content",
    ] {
        let said = answered(&did, status, b"[]".to_vec());
        assert!(said.is_err(), "{status}: {said:?}");
    }
}

#[test]
fn a_directory_that_answers_a_byte_at_a_time_is_given_up_on() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100000\r\n\r\n");
        // For twenty seconds, so that this ends whatever comes of it.
        for _ in 0..200 {
            if stream.write_all(b" ").is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    let began = Instant::now();
    let said = find(&url, "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa");
    assert!(said.is_err(), "{said:?}");
    let took = began.elapsed();
    assert!(took < Duration::from_secs(14), "it was waited for {took:?}");
}
