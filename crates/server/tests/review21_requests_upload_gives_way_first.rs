//! Review of d5a7069. What is said here was so there, and is mended since.
//!
//! Shows that when every place is taken, a file an app is sending with an
//! OAuth token loses its place before connections that ask for nothing. Its
//! wait is counted from its first byte however fast the rest comes, so any
//! upload is older than whoever connected after it began, and a stranger who
//! opens as many connections as there are places and says nothing ends it.
//! So does one who is as many times slow to send a sign-in, which a proxy in
//! front of the server passes on where it would keep silence to itself. The
//! controls: with an app password the same upload is finished, and so is
//! an app's if the quiet connections were there before it began.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod oauth_support;

use oauth_support::{
    Client, HANDLE, HOST, ORIGIN, Reply, Server, connect, read_reply, request, start_with,
};
use serde_json::json;
use solarpds_server::Limits;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const PLACES: usize = 4;
const PATH: &str = "/xrpc/com.atproto.repo.uploadBlob";
/// How the file is sent: this many pieces of this size, one after another.
const PIECES: usize = 20;
const PIECE: usize = 64 * 1024;
const BETWEEN: Duration = Duration::from_millis(20);

fn server(name: &str) -> Server {
    let limits = Limits {
        max_connections: PLACES,
        ..Limits::default()
    };
    start_with(name, limits, &[])
}

/// The headers of an app's upload.
fn with_oauth(server: &Server) -> String {
    let app = Client::public(1);
    let access = app.sign_in(server, "atproto blob:video/mp4").access;
    let target = "com.atproto.server.getSession";
    let reply = app.call(server, &access, "GET", target, "", "");
    assert_eq!(reply.status, 200, "{}", reply.text());
    let url = format!("{ORIGIN}{PATH}");
    let proof = app.proof("POST", &url, Some(&access), json!({}));
    format!("Authorization: DPoP {access}\r\nDPoP: {proof}\r\n")
}

/// The headers of the same upload with an app password.
fn with_app_password(server: &Server) -> String {
    let sign_in = json!({"identifier": HANDLE, "password": server.app_password});
    let reply = request(
        server,
        "POST",
        "/xrpc/com.atproto.server.createSession",
        "Content-Type: application/json\r\n",
        &sign_in.to_string(),
    );
    let token = reply.json()["accessJwt"].as_str().unwrap().to_owned();
    format!("Authorization: Bearer {token}\r\n")
}

/// Connections that have asked for nothing.
fn quiet(server: &Server, count: usize) -> Vec<TcpStream> {
    let quiet = (0..count).map(|_| connect(server)).collect();
    // Long enough for each to have been given its place.
    std::thread::sleep(Duration::from_millis(100));
    quiet
}

/// Sign-ins that nobody finishes, which need no password to begin.
fn slow_sign_ins(server: &Server, count: usize) -> Vec<TcpStream> {
    let slow = (0..count).map(|_| {
        let mut stream = connect(server);
        write!(
            stream,
            "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: {HOST}\r\n\
             Content-Type: application/json\r\nContent-Length: 100\r\n\r\n{{"
        )
        .unwrap();
        stream
    });
    let slow = slow.collect();
    std::thread::sleep(Duration::from_millis(100));
    slow
}

/// An upload the server has said yes to.
fn begun(server: &Server, headers: &str) -> TcpStream {
    let mut stream = connect(server);
    write!(
        stream,
        "POST {PATH} HTTP/1.1\r\nHost: {HOST}\r\n{headers}Content-Type: video/mp4\r\n\
         Content-Length: {}\r\nExpect: 100-continue\r\n\r\n",
        PIECES * PIECE
    )
    .unwrap();
    let mut go_on = [0u8; 25];
    stream.read_exact(&mut go_on).unwrap();
    assert_eq!(&go_on, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream
}

/// Sends some of the file without a pause anyone would call one.
fn send(stream: &mut TcpStream, pieces: usize) -> Result<(), std::io::Error> {
    for _ in 0..pieces {
        stream.write_all(&[7; PIECE])?;
        std::thread::sleep(BETWEEN);
    }
    Ok(())
}

/// Sends the file while a stranger takes as many places as there are, and
/// gives back the answer, or how the connection ended.
fn sent_among(
    server: &Server,
    headers: &str,
    strangers: fn(&Server, usize) -> Vec<TcpStream>,
) -> Result<Reply, std::io::Error> {
    let mut stream = begun(server, headers);
    send(&mut stream, PIECES / 2)?;
    let _strangers = strangers(server, PLACES);
    send(&mut stream, PIECES / 2)?;
    // Whether anything is coming at all.
    let n = stream.peek(&mut [0u8; 1])?;
    if n == 0 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(read_reply(&mut stream, false))
}

#[test]
fn an_apps_upload_is_finished_while_strangers_connect_and_say_nothing() {
    let server = server("upload-strangers");
    let headers = with_oauth(&server);
    match sent_among(&server, &headers, quiet) {
        Ok(reply) => assert_eq!(reply.status, 200, "{}", reply.text()),
        Err(e) => panic!("the upload was ended for connections that asked for nothing: {e}"),
    }
}

#[test]
fn an_apps_upload_is_finished_while_strangers_are_slow_to_sign_in() {
    let server = server("upload-sign-ins");
    let headers = with_oauth(&server);
    match sent_among(&server, &headers, slow_sign_ins) {
        Ok(reply) => assert_eq!(reply.status, 200, "{}", reply.text()),
        Err(e) => panic!("the upload was ended for sign-ins that nobody finished: {e}"),
    }
}

#[test]
fn control_an_app_passwords_upload_is_finished_among_the_same_strangers() {
    let server = server("upload-strangers-password");
    let headers = with_app_password(&server);
    for strangers in [quiet, slow_sign_ins] {
        let reply = sent_among(&server, &headers, strangers).unwrap();
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
}

#[test]
fn control_an_apps_upload_is_finished_if_the_strangers_were_there_first() {
    let server = server("upload-strangers-first");
    let headers = with_oauth(&server);
    let _before = quiet(&server, PLACES - 1);
    let mut stream = begun(&server, &headers);
    send(&mut stream, PIECES / 2).unwrap();
    let _newcomers = quiet(&server, PLACES - 1);
    send(&mut stream, PIECES / 2).unwrap();
    let reply = read_reply(&mut stream, false);
    assert_eq!(reply.status, 200, "{}", reply.text());
}
