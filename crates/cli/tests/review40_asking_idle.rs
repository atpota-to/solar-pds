//! Review of asking relays (round 40): what the thread that asks them costs a server
//! where nobody writes. Once the relay has said yes, it must not run at all until it
//! asks once more after twenty minutes: not for a reader of the firehose that pings, not
//! for whoever reads or signs in, and not for a change that is on no firehose. When a
//! reader leaves it may look once, and asks nothing.
//!
//! This held when it was written, and is kept: the budget is no wake-ups while idle,
//! and `tools/measure-server.py --crawl` is not part of the tests.
#![cfg(target_os = "linux")]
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
use solarpds_store::Store;
use solarpds_testkit::run;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:rrrrrrrrrrrrrrrrrrrrrrrr";
const LONG: Duration = Duration::from_secs(60);

fn program(dir: &TempDir) -> Command {
    let mut command = run::command(env!("CARGO_BIN_EXE_solarpds"));
    command.current_dir(&dir.0);
    command
}

/// A relay that says yes, and who asked it.
fn relay() -> (String, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tell, asked) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 1024];
            while !got.ends_with(b"\"}") {
                let n = stream.read(&mut piece).unwrap();
                assert!(n > 0);
                got.extend_from_slice(&piece[..n]);
            }
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
            if tell.send(()).is_err() {
                return;
            }
        }
    });
    (url, asked)
}

/// Stopped when the test ends.
struct Serving(Child, String);

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Serving {
    /// How often the thread that asks has gone to sleep, once it sleeps.
    fn ran(&self) -> u64 {
        let tasks = format!("/proc/{}/task", self.0.id());
        let task = std::fs::read_dir(tasks)
            .unwrap()
            .map(|task| task.unwrap().path())
            .find(|task| std::fs::read_to_string(task.join("comm")).is_ok_and(|c| c == "crawl\n"))
            .expect("no thread that asks");
        // Until it has not run for a moment.
        let began = Instant::now();
        let mut before = u64::MAX;
        loop {
            let status = std::fs::read_to_string(task.join("status")).unwrap();
            let of = |name: &str| {
                let line = status.lines().find(|line| line.starts_with(name)).unwrap();
                line.split_whitespace().nth(1).unwrap().to_owned()
            };
            let ran = of("voluntary_ctxt_switches:").parse().unwrap();
            if of("State:") == "S" && ran == before {
                return ran;
            }
            before = ran;
            assert!(began.elapsed() < LONG, "it does not come to rest");
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(&self.1).unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        stream
    }

    /// One request and all of its answer.
    fn ask(&self, head: &str, body: &str) -> String {
        let mut stream = self.connect();
        let length = body.len();
        let request = format!(
            "{head} HTTP/1.1\r\nhost: a\r\nconnection: close\r\ncontent-type: application/json\r\n\
             content-length: {length}\r\n\r\n{body}"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }
}

#[test]
fn the_thread_that_asks_sleeps_whatever_is_done_that_is_no_write() {
    let dir = TempDir::new("review40-asking-idle");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5b; 32]).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_micros()).unwrap();
    store.create_account(DID, &key, now).unwrap();
    let newest = store.newest_event().unwrap();
    drop(store);
    let made = program(&dir)
        .args(["app-password", "s.db", DID, "create", "phone"])
        .output()
        .unwrap();
    let made = String::from_utf8(made.stdout).unwrap();
    let password = made.lines().next().unwrap().rsplit(' ').next().unwrap();

    let (url, asked) = relay();
    let mut child = program(&dir)
        .args(["serve", "s.db", "--hostname", "pds.test"])
        .args(["--listen", "127.0.0.1:0", "--crawl", &url])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    out.read_line(&mut line).unwrap();
    let address = line.trim().strip_prefix("listening on ").unwrap();
    let server = Serving(child, address.to_owned());
    asked.recv_timeout(LONG).unwrap();

    // A reader of the firehose, as a relay is that has read all there is. Without a
    // cursor it would be told of the account first, as it comes right after the ask.
    let mut reader = server.connect();
    let handshake = format!(
        "GET /xrpc/com.atproto.sync.subscribeRepos?cursor={newest} HTTP/1.1\r\nhost: a\r\n\
         connection: upgrade\r\nupgrade: websocket\r\nsec-websocket-version: 13\r\n\
         sec-websocket-key: AAAAAAAAAAAAAAAAAAAAAA==\r\n\r\n"
    );
    reader.write_all(handshake.as_bytes()).unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8];
        reader.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    assert!(head.starts_with(b"HTTP/1.1 101"));
    let mut ping = || {
        reader.write_all(&[0x89, 0x80, 1, 2, 3, 4]).unwrap();
        let mut pong = [0u8; 2];
        reader.read_exact(&mut pong).unwrap();
        assert_eq!(pong, [0x8a, 0]);
    };
    // The first has the store looked at, since nobody had yet.
    ping();

    let before = server.ran();
    for _ in 0..100 {
        ping();
    }
    assert_eq!(server.ran(), before, "it runs when a reader pings");
    let path = format!("GET /xrpc/com.atproto.sync.getLatestCommit?did={DID}");
    for _ in 0..50 {
        assert!(server.ask(&path, "").starts_with("HTTP/1.1 200"));
    }
    assert_eq!(server.ran(), before, "it runs when somebody reads");
    let who = format!("{{\"identifier\":\"{DID}\",\"password\":\"{password}\"}}");
    for _ in 0..3 {
        let answer = server.ask("POST /xrpc/com.atproto.server.createSession", &who);
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        ping();
    }
    assert_eq!(server.ran(), before, "it runs when somebody signs in");
    drop(reader);
    let after = server.ran();
    assert!(after <= before + 2, "{before} and then {after}");
    assert!(
        asked.try_recv().is_err(),
        "it was asked though nobody wrote"
    );
}
