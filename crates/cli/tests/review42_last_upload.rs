//! Review of the last mends: uploads that the disk or the client ends, side by side.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::panic)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

const PROGRAM: &str = env!("CARGO_BIN_EXE_solarpds");
const DID: &str = "did:web:a.example.com";

#[test]
fn the_disk_is_told_from_the_client_and_nothing_is_left() {
    let dir = TempDir::new("review42-last-upload");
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
    let open = |head: &str| {
        let mut stream = TcpStream::connect(&address).unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        stream
    };
    let all = |mut stream: TcpStream| {
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        String::from_utf8_lossy(&answer).into_owned()
    };
    let who = format!(r#"{{"identifier":"{DID}","password":"{password}"}}"#);
    let mut s = open(&format!(
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: pds.example.com\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        who.len()
    ));
    s.write_all(who.as_bytes()).unwrap();
    let session = all(s);
    let token = session
        .split_once(r#""accessJwt":""#)
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
        .to_owned();
    let head = format!(
        "POST /xrpc/com.atproto.repo.uploadBlob HTTP/1.1\r\nHost: pds.example.com\r\nAuthorization: Bearer {token}\r\nContent-Type: image/png\r\n"
    );

    // The client goes away, is wrong about a chunk, or says too little: no answer, no log.
    let mut s = open(&format!("{head}Content-Length: 100000\r\n\r\n"));
    s.write_all(&[7; 5000]).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(all(s), "");
    let mut s = open(&format!("{head}Transfer-Encoding: chunked\r\n\r\n"));
    s.write_all(b"zz\r\n").unwrap();
    assert_eq!(all(s), "");

    // No room, all of it sent before anything is read, kept alive as asked for, and in chunks.
    for chunked in [false, true] {
        let size = 40 << 20;
        let how = if chunked {
            "Transfer-Encoding: chunked".into()
        } else {
            format!("Content-Length: {size}")
        };
        let mut s = open(&format!("{head}{how}\r\n\r\n"));
        let mut sent = 0;
        while sent < size {
            let piece = [7u8; 65536];
            if chunked {
                s.write_all(b"10000\r\n").unwrap();
            }
            s.write_all(&piece).unwrap();
            if chunked {
                s.write_all(b"\r\n").unwrap();
            }
            sent += piece.len();
        }
        let answer = all(s);
        assert!(answer.starts_with("HTTP/1.1 503"), "{answer:?}");
        assert!(answer.contains("NotEnoughResources"), "{answer:?}");
        assert!(
            answer.to_ascii_lowercase().contains("connection: close"),
            "{answer}"
        );
        assert_eq!(answer.matches("HTTP/1.1").count(), 1, "{answer}");
    }
    let mut left = Vec::new();
    for account in std::fs::read_dir(format!("{path}.blobs"))
        .unwrap()
        .flatten()
    {
        left.extend(
            std::fs::read_dir(account.path())
                .unwrap()
                .flatten()
                .map(|f| f.file_name()),
        );
    }
    assert!(left.is_empty(), "{left:?}");
    let mut s = open(&format!(
        "{head}Connection: close\r\nContent-Length: 5\r\n\r\n"
    ));
    s.write_all(b"hello").unwrap();
    let small = all(s);
    assert!(small.starts_with("HTTP/1.1 200"), "{small}");
    server.kill().unwrap();
    server.wait().unwrap();
    let mut log = String::new();
    server
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut log)
        .unwrap();
    println!("{log}");
    assert_eq!(log.matches("taking an upload in").count(), 2, "{log}");
}
