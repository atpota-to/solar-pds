//! Review 42, the guide: a picture that comes to a server whose disk is full.
//!
//! Its bytes go to a scratch file as they come. If there is no room for them,
//! `serve.rs` takes the error for one of the connection, as when the app has gone away:
//! it closes the connection without an answer, and says nothing in the log. Behind Caddy
//! that is a 502, as if the server were not running. Whoever posts or signs in on the
//! same full disk is told 500, and the log has the reason.
//!
//! It was so before the last round.

#![cfg(unix)]
#![allow(clippy::unwrap_used)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

const PROGRAM: &str = env!("CARGO_BIN_EXE_solarpds");
const DID: &str = "did:web:a.example.com";

#[test]
fn an_upload_that_there_is_no_room_for_is_answered_and_said_in_the_log() {
    let dir = TempDir::new("review42-no-room");
    let path = dir.file("s.db");
    let path = path.to_str().unwrap();
    let run = |args: &[&str]| {
        let ran = Command::new(PROGRAM).args(args).output().unwrap();
        assert!(ran.status.success(), "{ran:?}");
        String::from_utf8(ran.stdout).unwrap()
    };
    run(&["create-account", path, DID]);
    let said = run(&["app-password", path, DID, "create", "phone"]);
    let is_one = |word: &&str| word.len() == 19 && word.matches('-').count() == 3;
    let password = said.split_whitespace().find(is_one).unwrap();

    // It can make no file larger than 2 MiB, which to whoever writes one is what a full
    // disk is. Without the first, such a file ends the process.
    let mut server = Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 4096; exec \"$@\"", "sh"])
        .args([PROGRAM, "serve", path, "--hostname", "pds.example.com"])
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut listening = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut listening)
        .unwrap();
    let address = listening.trim().rsplit(' ').next().unwrap().to_owned();
    let post = |method: &str, head: &str, body: &[u8]| {
        let mut stream = TcpStream::connect(&address).unwrap();
        let length = body.len();
        let head = format!(
            "POST /xrpc/com.atproto.{method} HTTP/1.1\r\nHost: pds.example.com\r\n\
             Connection: close\r\nContent-Length: {length}\r\n{head}\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).unwrap();
        // It may have stopped reading.
        let _ = stream.write_all(body);
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        String::from_utf8_lossy(&answer).into_owned()
    };
    let who = format!(r#"{{"identifier":"{DID}","password":"{password}"}}"#);
    let json = "Content-Type: application/json";
    let session = post("server.createSession", json, who.as_bytes());
    let token = session.split_once(r#""accessJwt":""#).unwrap().1;
    let token = token.split_once('"').unwrap().0;
    let head = format!("Authorization: Bearer {token}\r\nContent-Type: image/png");

    let small = post("repo.uploadBlob", &head, &[7; 5_000]);
    assert!(small.starts_with("HTTP/1.1 200"), "{small}");
    let large = post("repo.uploadBlob", &head, &vec![7; 3 << 20]);
    server.kill().unwrap();
    server.wait().unwrap();
    let mut log = String::new();
    let mut err = server.stderr.take().unwrap();
    err.read_to_string(&mut log).unwrap();
    assert!(
        large.starts_with("HTTP/1.1 5"),
        "it was answered with {large:?}, and the log says {log:?}"
    );
    assert!(log.contains("too large"), "the log says {log:?}");
}
