//! a4b4901 has `plc_directory::submit` (crates/server/src/plc_directory.rs)
//! say whether an operation never reached the directory (`NotSent`), and
//! counts only `solarpds_fetch::Error::Url` and `Error::Connect` as that.
//! But the TLS handshake is done inside the first write of the request
//! (crates/fetch/src/lib.rs, `open`: `input.write_all(&head)` on a rustls
//! `StreamOwned`), so a handshake that fails comes back as `Error::Io`, and
//! `submit` calls it `Unknown`: "sent, and no answer says whether it was
//! taken". No byte of the request can have left before the handshake is
//! done (rustls sends no early data unless told to), so the directory cannot
//! have it. `move-out` then leaves the account deactivated here, with the
//! directory still naming this server and the new server's account
//! deactivated: active nowhere, and the operator told it is not known
//! whether the directory took it.
//!
//! The directory here is a stand-in on loopback that breaks the handshake:
//! one closes the connection as soon as it has it, as a loaded TLS front
//! may, the other answers in plain HTTP, as a front set up wrongly would.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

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

/// A listener that does `then` with each connection it is given.
fn front(then: fn(std::net::TcpStream)) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            then(stream.unwrap());
        }
    });
    format!("https://127.0.0.1:{port}")
}

#[test]
fn a_handshake_cut_off_by_the_directory_is_not_sent() {
    let base = front(drop);
    let got = submit(&base, DID, &op());
    assert!(
        matches!(got, Err(SubmitError::NotSent(_))),
        "nothing can have reached the directory before the handshake was done, \
         yet submit says {got:?}"
    );
}

#[test]
fn a_handshake_answered_in_plain_http_is_not_sent() {
    let base = front(|mut stream| {
        let mut hello = [0u8; 4096];
        let _ = stream.read(&mut hello);
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nconnection: close\r\n\r\n");
    });
    let got = submit(&base, DID, &op());
    assert!(
        matches!(got, Err(SubmitError::NotSent(_))),
        "nothing can have reached the directory before the handshake was done, \
         yet submit says {got:?}"
    );
}

#[test]
fn a_connection_refused_is_not_sent() {
    // The control: nothing listening, so the connection is refused.
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let got = submit(&format!("https://127.0.0.1:{port}"), DID, &op());
    assert!(matches!(got, Err(SubmitError::NotSent(_))), "{got:?}");
}
