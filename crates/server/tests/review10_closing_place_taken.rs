//! b47de1f has `close_gently` (crates/server/src/serve.rs) mark the place
//! waiting, so that a newcomer may take it while the server waits for the
//! client to go. That wait is there for a client still sending a body the
//! server will not read: "a proxy passing on a large body takes a moment
//! to stop, and closing on it before then loses the answer". A newcomer
//! that takes the place ends the connection at once (`Places::displace`
//! shuts the socket), the server closes with the body still arriving, and
//! the kernel resets the connection: the client's next write fails, which
//! is where a proxy such as nginx gives up and answers 502.
//!
//! Places go oldest-waiting first, and a closing connection is marked
//! waiting only when it begins to close, so it is the one taken whenever
//! every connection newer than it is idle. Sixty-five plain connections
//! that send nothing are enough: no request, no token. Before b47de1f the
//! closing connection was busy and kept its place; the crowd only took one
//! another's.
//!
//! The answer here is the one an app most needs to read: `ExpiredToken`
//! to an upload, on which it refreshes and tries again.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:cccccccccccccccccccccccc";
const HOST: &str = "pds.test";

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x95; 32]).unwrap()
}

/// A server with the default limits, 64 places, and an access token for
/// its account that ran out an hour ago.
fn start(name: &str) -> (SocketAddr, String, TempDir) {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let now = 1_800_000_000_000_000;
    store.create_account(DID, &key(), now).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, now)
        .unwrap();
    let token_key = store.app_passwords(&account).unwrap()[0].token_key.clone();
    let secret = store.secret("session").unwrap();
    let iat = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 3 * 3600;
    let claims = format!(
        r#"{{"scope":"com.atproto.appPass","sub":"{DID}","aud":"did:web:{HOST}","app":"phone","appKey":"{token_key}","iat":{iat},"exp":{}}}"#,
        iat + 7200
    );
    let expired = solarpds_repo::token::sign("at+jwt", claims.as_bytes(), &secret).unwrap();
    let app = App::new(
        store,
        Config {
            hostname: HOST.into(),
        },
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        panic!(
            "the listener stopped: {}",
            serve(listener, app, Limits::default())
        )
    });
    (address, expired, dir)
}

/// What became of an upload sent as a proxy passes one on while it comes
/// in: the head, then 64 KiB every 25 ms, 60 of them, and only then the
/// answer read. The server refuses the token at once and reads none of
/// the body. Returns the write error, if a write failed, and the answer's
/// first line, if one could be read.
fn upload(address: SocketAddr, token: &str, crowd: bool) -> (Option<String>, Option<String>) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let piece = vec![0x55u8; 64 * 1024];
    let pieces = 60;
    write!(
        stream,
        "POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: {HOST}\r\n\
         Authorization: Bearer {token}\r\nContent-Type: image/jpeg\r\n\
         Content-Length: {}\r\n\r\n",
        piece.len() * pieces
    )
    .unwrap();
    // Others arrive while it is sent: sixty-five connections that say
    // nothing, enough to fill every place but this one's and one more.
    let crowd = crowd.then(|| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let held: Vec<TcpStream> = (0..65)
                .filter_map(|_| TcpStream::connect(address).ok())
                .collect();
            std::thread::sleep(Duration::from_secs(3));
            held.len()
        })
    });
    let began = Instant::now();
    let mut failed = None;
    for _ in 0..pieces {
        if let Err(e) = stream.write_all(&piece) {
            failed = Some(format!("{e} after {:?}", began.elapsed()));
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // The whole answer, to the end of the connection or a failed read.
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    let ended = loop {
        match stream.read(&mut buf) {
            Ok(0) => break String::from("closed"),
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) => break format!("read failed: {e}"),
        }
    };
    let answer = (!got.is_empty()).then(|| {
        let text = String::from_utf8_lossy(&got);
        let body = text.split("\r\n\r\n").nth(1).unwrap_or_default();
        format!("{} {body} ({ended})", text.get(9..12).unwrap_or_default())
    });
    if let Some(crowd) = crowd {
        eprintln!("the crowd held {} connections", crowd.join().unwrap());
    }
    (failed, answer)
}

#[test]
fn a_crowd_that_says_nothing_cuts_short_a_refused_upload() {
    let (address, expired, _dir) = start("review10-closing-place-taken");
    let (failed, answer) = upload(address, &expired, true);
    eprintln!("write error: {failed:?}; answer: {answer:?}");
    assert!(
        failed.is_none()
            && answer
                .as_deref()
                .is_some_and(|a| a.starts_with("400") && a.contains("ExpiredToken")),
        "while the server waited for the rest of a refused upload, sixty-five idle \
         connections took its place: the client's writes failed ({failed:?}), where a \
         proxy gives up; the answer, read after: {answer:?}"
    );
}

#[test]
fn the_same_upload_with_no_crowd_is_answered() {
    // The control: nobody else arrives, and the server takes in the body it
    // will not read until the client has sent it all.
    let (address, expired, _dir) = start("review10-closing-place-control");
    let (failed, answer) = upload(address, &expired, false);
    eprintln!("write error: {failed:?}; answer: {answer:?}");
    assert!(failed.is_none(), "{failed:?}");
    let answer = answer.unwrap();
    assert!(
        answer.starts_with("400") && answer.contains("ExpiredToken"),
        "{answer}"
    );
}
