//! A server whose clock is right and that holds it for ahead all the same, as after
//! somebody it had asked had the wrong time, or after its machine had stood still and
//! was set right by the network.
//!
//! Only another answer puts that right. A server is not asked for anything by itself that
//! would bring one if its only app does nothing but write, and a write that is refused
//! was nothing to ask a relay about. So writes stayed closed until somebody started the
//! server again. Now a relay is asked for such a write as for one that was made.
//!
//! In real time, with a relay that is away at first, since one that has said yes is left
//! alone for twenty minutes: `cargo test -p solarpds-server --test clock_right_again --
//! --ignored`. `src/crawl_tests.rs` holds the times without waiting for them. What was
//! heard is one thing for the whole program, so this is one test.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Crawl, Failed, Limits, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:ooooooooooooooooooooooooo";

/// How often the relay was asked.
static ASKED: AtomicU32 = AtomicU32::new(0);

/// An answer with this date comes: so many seconds from what the clock says.
fn heard(from_now: i64) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let mut date = Vec::new();
    let seconds = now.as_secs().checked_add_signed(from_now).unwrap();
    solarpds_http::http_date(seconds, &mut date);
    solarpds_fetch::clock::hear("relay.example", std::str::from_utf8(&date).unwrap());
}

fn post(address: SocketAddr, method: &str, token: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "POST /xrpc/com.atproto.{method} HTTP/1.1\r\nHost: pds.test\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n{token}\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    (answer[9..12].parse().unwrap(), answer)
}

/// Waits for this, for no longer than two minutes.
fn until(what: &str, is_so: impl Fn() -> bool) {
    let began = Instant::now();
    while !is_so() {
        assert!(began.elapsed() < Duration::from_secs(120), "{what}");
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
#[ignore = "takes two minutes"]
fn an_app_that_only_writes_is_not_shut_out_for_good() {
    let dir = TempDir::new("clock-right-again");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_micros()).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x6f; 32]).unwrap();
    store.create_account(DID, &key, now).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let password = store.create_app_password(&account, "phone", false, now);
    let password = password.unwrap();
    let hostname = "pds.test".into();
    let mut app = App::new(store, Config { hostname }).unwrap();
    // It is away twice, and then says yes and what time it is.
    let request = |_: &str| {
        if ASKED.fetch_add(1, Ordering::Relaxed) < 2 {
            let (why, answered) = ("connecting: no".into(), false);
            return Err(Failed { why, answered });
        }
        heard(0);
        Ok(())
    };
    let relays = vec!["relay.example".into()];
    app.set_crawl(Crawl::new("pds.test", relays, Box::new(request)));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener, app, Limits::default()));

    let who = format!(r#"{{"identifier":"{DID}","password":"{password}"}}"#);
    let (status, answer) = post(address, "server.createSession", "", &who);
    assert_eq!(status, 200, "{answer}");
    let token = answer.split_once(r#""accessJwt":""#).unwrap().1;
    let token = token.split_once('"').unwrap().0;
    let token = format!("Authorization: Bearer {token}\r\n");
    let write = || {
        let body = format!(
            r#"{{"repo":"{DID}","validate":false,"collection":"com.example.a","record":{{"$type":"com.example.a"}}}}"#
        );
        post(address, "repo.createRecord", &token, &body).0
    };

    // The next ask would be in ten minutes, as long as nothing is written.
    until("it is not asked", || ASKED.load(Ordering::Relaxed) == 2);
    heard(-3600);
    assert_eq!(write(), 503);
    until("nobody says that the clock is right", || write() == 200);
    assert_eq!(ASKED.load(Ordering::Relaxed), 3);
}
