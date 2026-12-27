//! Review of 4f3ff35. A number that no test held.
//!
//! What apps are sending gives up its place last only while it has no more
//! than a quarter of the places (`admit` in `serve.rs`, and docs/server.md
//! says so). That it is a quarter and not a half no test says: with
//! `max_connections / 2` every other test passes, and an app with thirty-two
//! slow uploads would keep half of the server from everyone else.
//!
//! Nor does one say that uploads told to go are not counted any more while
//! they are on their way out. If they were, a crowd that comes at once would
//! put out more than are over the quarter.
//!
//! The control is a quarter of the places, which are kept.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, HOST, ORIGIN, Server, connect, start_with};
use serde_json::json;
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const PLACES: usize = 8;
const PATH: &str = "/xrpc/com.atproto.repo.uploadBlob";

/// An upload of the app's, let in and with nothing sent of it yet.
fn upload(server: &Server, app: &Client, access: &str) -> TcpStream {
    let proof = app.proof("POST", &format!("{ORIGIN}{PATH}"), Some(access), json!({}));
    let mut stream = connect(server);
    write!(
        stream,
        "POST {PATH} HTTP/1.1\r\nHost: {HOST}\r\nAuthorization: DPoP {access}\r\n\
         DPoP: {proof}\r\nContent-Type: video/mp4\r\nContent-Length: 1000000\r\n\
         Expect: 100-continue\r\n\r\n"
    )
    .unwrap();
    let mut go_on = [0u8; 25];
    stream.read_exact(&mut go_on).unwrap();
    assert_eq!(&go_on, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream
}

/// How many of so many uploads still have their place once so many others have
/// come at once and said nothing.
fn left_of(name: &str, uploads: usize, others: usize) -> usize {
    let limits = Limits {
        max_connections: PLACES,
        ..Limits::default()
    };
    let server = start_with(name, limits, &[]);
    let app = Client::public(1);
    let access = app.sign_in(&server, "atproto blob:*/*").access;
    let who = "com.atproto.server.getSession";
    assert_eq!(app.call(&server, &access, "GET", who, "", "").status, 200);
    // The connections of the calls above are over before the places count.
    std::thread::sleep(Duration::from_millis(200));
    let uploads: Vec<TcpStream> = (0..uploads)
        .map(|_| upload(&server, &app, &access))
        .collect();
    let _quiet: Vec<TcpStream> = (0..others).map(|_| connect(&server)).collect();
    std::thread::sleep(Duration::from_millis(300));
    let there = |stream: &&TcpStream| {
        stream.set_nonblocking(true).unwrap();
        let ended = stream.peek(&mut [0u8; 1]);
        ended.is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    };
    uploads.iter().filter(there).count()
}

#[test]
fn of_uploads_that_have_more_than_a_quarter_of_the_places_the_oldest_makes_room() {
    // The first five of the others take the places that are free.
    assert_eq!(left_of("review23-truth-over-a-quarter", 3, 6), 2);
}

#[test]
fn a_crowd_that_comes_at_once_puts_out_no_more_uploads_than_are_over_a_quarter() {
    assert_eq!(left_of("review23-truth-crowd", PLACES, 24), 2);
}

#[test]
fn control_uploads_that_have_a_quarter_of_the_places_keep_them() {
    assert_eq!(left_of("review23-truth-a-quarter", 2, 7), 2);
}
