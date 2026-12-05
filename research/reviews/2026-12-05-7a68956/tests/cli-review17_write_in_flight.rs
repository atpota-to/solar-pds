//! Review of 7a68956: a write whose head reached the server before
//! `solarpds wind-down` and whose body came after is taken and committed
//! after wind-down has said "the store is checkpointed: the power can go".
//! The gate in `run_procedure` is looked at once, before the body; nothing
//! looks again when the write reaches the store.
//!
//! What is asked: once wind-down has said the power can go and the write
//! has been answered, either the write was refused, or it is in the
//! checkpointed file (the write-ahead log is empty). Either fix passes: a
//! check of the power state inside the write's own transaction, or a
//! wind-down that waits for writes under way.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use serde_json::{Value, json};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

const DID: &str = "did:plc:rrrrrrrrrrrrrrrrrrrrrrrr";

fn program() -> Command {
    match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn now_micros() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros(),
    )
    .unwrap()
}

/// A store with one account and an app password for it; the password.
fn setup(dir: &TempDir) -> String {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5b; 32]).unwrap();
    let now = now_micros();
    store.create_account(DID, &key, now).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, now)
        .unwrap()
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &TempDir) -> (Server, String) {
    let mut child = program()
        .current_dir(&dir.0)
        .args([
            "serve",
            "s.db",
            "--hostname",
            "pds.test",
            "--listen",
            "127.0.0.1:0",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line
        .trim()
        .strip_prefix("listening on ")
        .unwrap_or_else(|| panic!("{line}"))
        .to_owned();
    (Server(child), address)
}

fn read_reply(stream: &mut TcpStream) -> (u16, Value) {
    let mut got = Vec::new();
    let _ = stream.read_to_end(&mut got);
    let end = got
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no head in {:?}", String::from_utf8_lossy(&got)));
    (
        String::from_utf8_lossy(&got[9..12]).parse().unwrap(),
        serde_json::from_slice(&got[end + 4..]).unwrap_or(Value::Null),
    )
}

fn sign_in(address: &str, password: &str) -> String {
    let body = json!({"identifier": DID, "password": password}).to_string();
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "POST /xrpc/com.atproto.server.createSession HTTP/1.1\r\nHost: pds.test\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let (status, json) = read_reply(&mut stream);
    assert_eq!(status, 200, "{json}");
    json["accessJwt"].as_str().unwrap().to_owned()
}

fn create_body(text: &str) -> Vec<u8> {
    json!({"repo": DID, "collection": "app.bsky.feed.post", "record": {
        "$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-12-01T00:00:00.000Z"}})
    .to_string()
    .into_bytes()
}

/// The head of a createRecord, written to a new connection.
fn begin_create(address: &str, access: &str, body: &[u8]) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    write!(
        stream,
        "POST /xrpc/com.atproto.repo.createRecord HTTP/1.1\r\nHost: pds.test\r\n\
         Authorization: Bearer {access}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream
}

/// The size of the write-ahead log, read without opening the store, which
/// as the last connection to close would empty it.
fn wal_len(dir: &TempDir) -> u64 {
    std::fs::metadata(dir.file("s.db-wal")).map_or(0, |m| m.len())
}

fn wind_down(dir: &TempDir) -> std::thread::JoinHandle<Output> {
    let at = dir.0.clone();
    std::thread::spawn(move || {
        program()
            .current_dir(at)
            .args(["wind-down", "s.db"])
            .output()
            .unwrap()
    })
}

#[test]
fn a_write_whose_body_comes_after_wind_down_is_not_taken_after_the_checkpoint() {
    let dir = TempDir::new("review17-in-flight");
    let password = setup(&dir);
    let (server, address) = serve(&dir);
    let access = sign_in(&address, &password);

    let body = create_body("written after the power could go");
    let mut stream = begin_create(&address, &access, &body);
    let (first, last) = body.split_at(body.len() - 10);
    stream.write_all(first).unwrap();
    // The server has the head, has found writes open and the token good,
    // and is waiting for the last ten bytes.
    std::thread::sleep(Duration::from_millis(500));

    let winding = wind_down(&dir);
    // Long enough for wind-down to finish if nothing holds it back.
    std::thread::sleep(Duration::from_secs(2));
    stream.write_all(last).unwrap();
    let (status, json) = read_reply(&mut stream);
    let wound = winding.join().unwrap();
    assert!(wound.status.success(), "{}", text(&wound));
    assert!(
        text(&wound).contains("the power can go"),
        "{}",
        text(&wound)
    );
    // Before the server stops: the last connection to close would empty
    // the log.
    let wal = wal_len(&dir);
    drop(server);
    assert!(
        status == 503 || wal == 0,
        "wind-down said the power can go, and then a write was taken ({status} {json}) \
         and left {wal} bytes in the write-ahead log"
    );
}

/// The control: a write whose body is all there before wind-down is taken,
/// and wind-down's checkpoint leaves the log empty.
#[test]
fn control_a_write_done_before_wind_down_is_checkpointed() {
    let dir = TempDir::new("review17-in-flight-control");
    let password = setup(&dir);
    let (server, address) = serve(&dir);
    let access = sign_in(&address, &password);

    let body = create_body("written before winding down");
    let mut stream = begin_create(&address, &access, &body);
    stream.write_all(&body).unwrap();
    let (status, json) = read_reply(&mut stream);
    assert_eq!(status, 200, "{json}");

    let wound = wind_down(&dir).join().unwrap();
    assert!(wound.status.success(), "{}", text(&wound));
    assert_eq!(wal_len(&dir), 0);

    // And a write begun after it is refused.
    let mut stream = begin_create(&address, &access, &body);
    stream.write_all(&body).unwrap();
    let (status, _) = read_reply(&mut stream);
    assert_eq!(status, 503);
    assert_eq!(wal_len(&dir), 0);
    drop(server);
}
