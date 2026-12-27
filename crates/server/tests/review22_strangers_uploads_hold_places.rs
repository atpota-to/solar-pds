//! Review of 58add5f. What is said here was so there, and is mended since.
//!
//! Since 0671638 the body of a request from an app someone signed in to with
//! OAuth gives up its place only when no connection that anyone may open
//! can. A new connection is one of those from the moment it is let in until
//! its request has been read. So once one app has a slow body in every
//! place, whoever comes next is given one place, and whoever comes after
//! that is given the same one: the first is cut off before it is answered,
//! and the app's sixty-three bodies stay where they are. Before, the oldest
//! of the app's bodies made room for each.
//!
//! That is what `run_procedure` says must not happen: "Slow uploads could
//! otherwise hold every place, and the person who let the app in would find
//! their own server busy." An upload may take half a minute for each 64 KiB
//! and be 128 MiB long, which is seventeen hours, and ending the session does
//! not end it.
//!
//! The controls: the same visitors are all answered when nothing is being
//! uploaded, and one by one they are answered while the app has every place.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{Client, DID, HOST, ORIGIN, Server, connect, start};
use serde_json::json;
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const PATH: &str = "/xrpc/com.atproto.repo.uploadBlob";
/// How many visitors come at once: a page with sixteen pictures.
const VISITORS: usize = 16;

/// Uploads of one app's, each let in and with nothing sent of it yet, as many
/// as there are places.
fn uploads(server: &Server) -> Vec<TcpStream> {
    let app = Client::public(1);
    let access = app.sign_in(server, "atproto blob:*/*").access;
    let who = "com.atproto.server.getSession";
    let reply = app.call(server, &access, "GET", who, "", "");
    assert_eq!(reply.status, 200, "{}", reply.text());
    let begin = |_| {
        let proof = app.proof("POST", &format!("{ORIGIN}{PATH}"), Some(&access), json!({}));
        let mut stream = connect(server);
        write!(
            stream,
            "POST {PATH} HTTP/1.1\r\nHost: {HOST}\r\nAuthorization: DPoP {access}\r\n\
             DPoP: {proof}\r\nContent-Type: video/mp4\r\nContent-Length: 134217728\r\n\
             Expect: 100-continue\r\n\r\n"
        )
        .unwrap();
        let mut go_on = [0u8; 25];
        stream.read_exact(&mut go_on).unwrap();
        assert_eq!(&go_on, b"HTTP/1.1 100 Continue\r\n\r\n");
        stream
    };
    (0..Limits::default().max_connections).map(begin).collect()
}

/// How many of the uploads still have their place.
fn going_on(uploads: &[TcpStream]) -> usize {
    let there = |stream: &&TcpStream| {
        stream.set_nonblocking(true).unwrap();
        let ended = stream.peek(&mut [0u8; 1]);
        ended.is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    };
    uploads.iter().filter(there).count()
}

/// Asks for something anyone may ask for, `wait` after connecting, and says
/// whether there was an answer.
fn visit(server: &Server, wait: Duration) -> bool {
    let mut stream = connect(server);
    std::thread::sleep(wait);
    let asked = write!(
        stream,
        "GET /xrpc/com.atproto.server.describeServer HTTP/1.1\r\nHost: {HOST}\r\n\r\n"
    );
    let mut start = [0u8; 12];
    asked.is_ok() && stream.read_exact(&mut start).is_ok() && &start == b"HTTP/1.1 200"
}

/// How many of sixteen visitors who come at once are answered.
fn answered(server: &Server, wait: Duration) -> usize {
    std::thread::scope(|scope| {
        let visitors: Vec<_> = (0..VISITORS)
            .map(|_| scope.spawn(|| visit(server, wait)))
            .collect();
        let answered = visitors.into_iter().map(|v| v.join().unwrap());
        answered.filter(|answered| *answered).count()
    })
}

#[test]
fn visitors_who_come_at_once_are_answered_while_an_app_has_an_upload_in_every_place() {
    let server = start("uploads-hold-places");
    let uploads = uploads(&server);
    let answered = answered(&server, Duration::from_millis(50));
    assert_eq!(
        answered,
        VISITORS,
        "of {VISITORS} visitors {answered} were answered, and {} of the app's {} uploads kept \
         their places",
        going_on(&uploads),
        uploads.len()
    );
}

#[test]
fn visitors_who_ask_as_soon_as_they_have_connected_are_answered_too() {
    let server = start("uploads-hold-places-quick");
    let uploads = uploads(&server);
    let answered = answered(&server, Duration::ZERO);
    assert_eq!(
        answered,
        VISITORS,
        "of {VISITORS} visitors {answered} were answered, and {} of the app's {} uploads kept \
         their places",
        going_on(&uploads),
        uploads.len()
    );
}

#[test]
fn visitors_are_answered_once_the_owner_has_ended_the_apps_session() {
    let server = start("uploads-session-ended");
    let uploads = uploads(&server);
    let store = server.store();
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(store.end_oauth_sessions(&account).unwrap().len(), 1);
    let answered = answered(&server, Duration::from_millis(50));
    assert_eq!(
        answered,
        VISITORS,
        "of {VISITORS} visitors {answered} were answered, and {} of the uploads of an app that is \
         signed out kept their places",
        going_on(&uploads)
    );
}

#[test]
fn control_the_same_visitors_are_answered_when_nothing_is_being_uploaded() {
    let server = start("uploads-hold-none");
    assert_eq!(answered(&server, Duration::from_millis(50)), VISITORS);
}

#[test]
fn control_visitors_who_come_one_by_one_are_answered_among_the_uploads() {
    let server = start("uploads-one-by-one");
    let _uploads = uploads(&server);
    for _ in 0..VISITORS {
        assert!(visit(&server, Duration::from_millis(50)));
    }
}
