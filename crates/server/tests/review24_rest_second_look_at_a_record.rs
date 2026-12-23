//! Review of 1383651. A rule that holds and that a changed test stopped
//! holding.
//!
//! The session is looked for once more after a large body is parsed, just
//! before a record is written (`write` in `crates/server/src/respond/procedure.rs`),
//! since the command line may have ended it meanwhile. Until 4f3ff35
//! `a_session_ended_by_another_process_while_its_body_is_parsed_writes_nothing`
//! in `oauth_requests.rs` held that. At 1383651 it tried up to four times, and
//! was content if one of them wrote nothing. But each tried to make a record at
//! the same place, `one`. With the look taken out the first try wrote it, and
//! the second was refused because "a record already exists there", which was
//! taken for the session having been looked for. So it passed, every time, and
//! so did every other test of the server. It is mended since.
//!
//! Here each try has a place of its own. This passes at 1383651, and fails if
//! `auth.still_there(app)?` is taken out of `write`.
//!
//! The control is the same request from a session that nobody ends.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HOST, ORIGIN, Server, connect, read_reply, start};
use serde_json::json;
use std::io::{Read, Write};
use std::time::Duration;

const NSID: &str = "com.atproto.repo.createRecord";

/// The account's newest commit. Each record is one of its own.
fn newest(server: &Server) -> String {
    let account = server.store().account(DID).unwrap().unwrap();
    format!("{:?}", account.rev)
}

/// What an app is told that sends a record which takes some 15 ms to parse
/// where the build is optimised, and six times that where it is not, and
/// whether it was written after `meanwhile` was done, which is while it is
/// parsed.
fn record(server: &Server, seed: u8, meanwhile: impl Fn()) -> (u16, bool) {
    let app = Client::public(seed);
    let access = app.sign_in(server, "atproto repo:*").access;
    let whoami = "com.atproto.server.getSession";
    let there = app.call(server, &access, "GET", whoami, "", "");
    assert_eq!(there.status, 200);
    let body = json!({
        "repo": DID,
        "collection": "app.bsky.feed.post",
        "rkey": format!("try-{seed}"),
        "validate": false,
        "record": {"$type": "app.bsky.feed.post", "many": vec![1; 300_000]},
    })
    .to_string();
    let path = format!("/xrpc/{NSID}");
    let url = format!("{ORIGIN}{path}");
    let proof = app.proof("POST", &url, Some(&access), json!({}));
    let mut stream = connect(server);
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {HOST}\r\nAuthorization: DPoP {access}\r\n\
         DPoP: {proof}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Expect: 100-continue\r\n\r\n",
        body.len()
    )
    .unwrap();
    let mut go_on = [0u8; 25];
    stream.read_exact(&mut go_on).unwrap();
    assert_eq!(&go_on, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream.write_all(body.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(10));
    meanwhile();
    let then = newest(server);
    let status = read_reply(&mut stream, false).status;
    (status, newest(server) != then)
}

#[test]
fn a_record_whose_session_is_ended_while_it_is_parsed_is_not_written_whatever_was_written_before() {
    let server = start("review24-rest-second-look");
    let end = || {
        let store = server.store();
        let account = store.account(DID).unwrap().unwrap();
        assert!(!store.end_oauth_sessions(&account).unwrap().is_empty());
    };
    // It may be ended just between the look and the write, which nothing keeps
    // it from. That will not be so each time.
    let told: Vec<_> = (1..5).map(|seed| record(&server, seed, end)).collect();
    assert!(told.contains(&(401, false)), "{told:?}");
}

#[test]
fn control_one_whose_session_nobody_ends_is_written() {
    let server = start("review24-rest-second-look-control");
    assert_eq!(record(&server, 1, || {}).0, 200);
}
