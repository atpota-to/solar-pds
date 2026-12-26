//! A server whose clock is ahead, by what it has heard from elsewhere: nothing is
//! written, whoever tries is told why, and it is all as before once the clock is right.
//!
//! What was heard is one thing for the whole program, so this is one test.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:ooooooooooooooooooooooooo";

/// An answer with this date comes: so many seconds from what the clock says.
fn heard(from_now: i64) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let mut date = Vec::new();
    let seconds = now.as_secs().checked_add_signed(from_now).unwrap();
    solarpds_http::http_date(seconds, &mut date);
    solarpds_fetch::clock::hear("relay.example", std::str::from_utf8(&date).unwrap());
}

fn call(address: SocketAddr, method: &str, token: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).unwrap();
    let verb = if body.is_empty() { "GET" } else { "POST" };
    write!(
        stream,
        "{verb} /xrpc/{method} HTTP/1.1\r\nHost: pds.test\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n{token}\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    (answer[9..12].parse().unwrap(), answer)
}

#[test]
fn nothing_is_written_while_the_clock_is_ahead() {
    let dir = TempDir::new("clock-ahead");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_micros()).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x6f; 32]).unwrap();
    store.create_account(DID, &key, now).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store.create_app_password(&account, "phone", false, now);
    let password = password.unwrap();
    let hostname = "pds.test".into();
    let app = App::new(store, Config { hostname }).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener, app, Limits::default()));

    let sign_in = || {
        let who = format!(r#"{{"identifier":"{DID}","password":"{password}"}}"#);
        let (status, answer) = call(address, "com.atproto.server.createSession", "", &who);
        assert_eq!(status, 200, "{answer}");
        let token = answer.split_once(r#""accessJwt":""#).unwrap().1;
        let token = token.split_once('"').unwrap().0;
        format!("Authorization: Bearer {token}\r\n")
    };
    let token = sign_in();
    let write = || {
        let body = format!(
            r#"{{"repo":"{DID}","validate":false,"collection":"com.example.a","record":{{"$type":"com.example.a"}}}}"#
        );
        call(address, "com.atproto.repo.createRecord", &token, &body)
    };
    let is_open = || {
        let status = call(address, "_status", "", "").1;
        let open = status.contains(r#""writes":true"#);
        assert!(open || status.contains(r#""writes":false"#), "{status}");
        open
    };

    // Nothing has been heard.
    assert_eq!(write().0, 200);
    // Five minutes are borne, by relays as well.
    heard(-290);
    assert_eq!(write().0, 200);
    assert!(is_open());

    heard(-310);
    let (status, answer) = write();
    assert_eq!(status, 503, "{answer}");
    assert!(answer.contains("it is ahead"), "{answer}");
    assert!(answer.contains("retry-after: 300\r\n"), "{answer}");
    assert!(!is_open());
    // Everything else goes on.
    sign_in();
    let list = format!("com.atproto.repo.listRecords?repo={DID}&collection=com.example.a");
    assert_eq!(call(address, &list, "", "").0, 200);

    // One that is behind harms nobody, and the last answer is what counts.
    heard(310);
    assert_eq!(write().0, 200);
    heard(-86_400);
    assert_eq!(write().0, 503);
    heard(0);
    assert_eq!(write().0, 200);
    assert!(is_open());
}
