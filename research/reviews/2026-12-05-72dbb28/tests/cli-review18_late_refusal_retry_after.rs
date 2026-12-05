//! Review of 72dbb28: a write whose head passed the gate before
//! `wind-down` and whose body came after is now refused by the store
//! (`Error::WritesClosed`), and the server answers 503 through
//! `impl From<solarpds_store::Error> for Failure`. That answer has no
//! `Retry-After`. The gate's refusal has one (what the supervisor gave with
//! `--retry-after`, or an hour), and so does `finish_upload`'s, which goes
//! through `writes_closed`; createRecord, putRecord, deleteRecord,
//! applyWrites and putPreferences do not. docs/power.md: "The refusal is
//! `ServiceUnavailable` with `Retry-After` set to what the supervisor gave".
//!
//! What is asked: the late refusal carries the same `Retry-After` as the
//! gate's.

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

const DID: &str = "did:plc:yyyyyyyyyyyyyyyyyyyyyyyy";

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
    let key = SigningKey::from_bytes(Curve::K256, &[0x79; 32]).unwrap();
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
    let (status, _, json) = read_reply_head(stream);
    (status, json)
}

/// The status, the head in lower case, and the body.
fn read_reply_head(stream: &mut TcpStream) -> (u16, String, Value) {
    let mut got = Vec::new();
    let _ = stream.read_to_end(&mut got);
    let end = got
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no head in {:?}", String::from_utf8_lossy(&got)));
    (
        String::from_utf8_lossy(&got[9..12]).parse().unwrap(),
        String::from_utf8_lossy(&got[..end]).to_ascii_lowercase(),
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

fn wind_down(dir: &TempDir) -> std::thread::JoinHandle<Output> {
    let at = dir.0.clone();
    std::thread::spawn(move || {
        program()
            .current_dir(at)
            .args(["wind-down", "s.db", "--retry-after", "5400"])
            .output()
            .unwrap()
    })
}

#[test]
fn a_write_refused_by_the_store_says_when_to_come_back() {
    let dir = TempDir::new("review18-late-retry-after");
    let password = setup(&dir);
    let (server, address) = serve(&dir);
    let access = sign_in(&address, &password);

    let body = create_body("its body came after wind-down");
    let mut stream = begin_create(&address, &access, &body);
    let (first, last) = body.split_at(body.len() - 10);
    stream.write_all(first).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let wound = wind_down(&dir).join().unwrap();
    assert!(wound.status.success(), "{}", text(&wound));
    stream.write_all(last).unwrap();
    let (status, head, json) = read_reply_head(&mut stream);
    drop(server);
    assert_eq!(status, 503, "{json}");
    assert!(
        head.contains("\r\nretry-after: 5400"),
        "the store's refusal of a write under way says nothing of when to come back, where \
         the gate's says 5400:\n{head}\n{json}"
    );
}

/// The control: a write begun after wind-down is refused at the gate, with
/// the supervisor's Retry-After.
#[test]
fn control_a_write_refused_at_the_gate_says_when() {
    let dir = TempDir::new("review18-late-retry-after-control");
    let password = setup(&dir);
    let (server, address) = serve(&dir);
    let access = sign_in(&address, &password);
    let wound = wind_down(&dir).join().unwrap();
    assert!(wound.status.success(), "{}", text(&wound));
    let body = create_body("begun after wind-down");
    let mut stream = begin_create(&address, &access, &body);
    stream.write_all(&body).unwrap();
    let (status, head, json) = read_reply_head(&mut stream);
    drop(server);
    assert_eq!(status, 503, "{json}");
    assert!(head.contains("\r\nretry-after: 5400"), "{head}");
}
