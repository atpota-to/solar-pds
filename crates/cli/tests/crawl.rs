//! `solarpds serve --crawl`, with relays that are stand-ins on this machine:
//! that they are asked, what is said of it, and that the server goes on
//! whatever they do. When one is asked again, hours later, is tried with a
//! time of its own in `crates/server/src/crawl_tests.rs`.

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
use solarpds_store::{PowerState, Store};
use solarpds_testkit::run;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DID: &str = "did:plc:rrrrrrrrrrrrrrrrrrrrrrrr";

/// How long anything is waited for before it counts as never coming.
const LONG: Duration = Duration::from_secs(60);

const OK: &str = "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";

fn program(dir: &TempDir) -> Command {
    let mut command = run::command(env!("CARGO_BIN_EXE_solarpds"));
    command.current_dir(&dir.0);
    command
}

/// A folder with a store in it that one account is in.
fn with_account(name: &str) -> TempDir {
    let dir = TempDir::new(&format!("cli-crawl-{name}"));
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x5b; 32]).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = u64::try_from(now.as_micros()).unwrap();
    store.create_account(DID, &key, now).unwrap();
    dir
}

/// A request to a relay.
struct Asked {
    /// All of it, as it came.
    request: String,
    /// The power state then.
    state: PowerState,
}

/// A relay on this machine that gives everyone this answer, once `may` says so
/// if there is one. Its address, and who asked.
fn relay(dir: &TempDir, answer: &str, may: Option<Receiver<()>>) -> (String, Receiver<Asked>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tell, asked) = channel();
    let (path, answer) = (dir.file("s.db"), answer.to_owned());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut got = Vec::new();
            let mut piece = [0u8; 1024];
            while !got.ends_with(b"\"}") {
                let n = stream.read(&mut piece).unwrap();
                assert!(n > 0, "{}", String::from_utf8_lossy(&got));
                got.extend_from_slice(&piece[..n]);
            }
            let store = Store::open_existing(&path).unwrap();
            let told = tell.send(Asked {
                request: String::from_utf8(got).unwrap(),
                state: store.power().unwrap().state,
            });
            if told.is_err() || may.as_ref().is_some_and(|may| may.recv().is_err()) {
                return;
            }
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    (url, asked)
}

/// A server, stopped when the test ends.
struct Serving {
    child: Child,
    address: String,
    /// Its standard error.
    error: Option<ChildStderr>,
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Serving {
    /// One that asks these relays.
    fn start(dir: &TempDir, relays: &[&str], more: &[&str]) -> Serving {
        let mut command = program(dir);
        command.args(["serve", "s.db", "--hostname", "pds.test"]);
        command.args(["--listen", "127.0.0.1:0"]).args(more);
        for relay in relays {
            command.args(["--crawl", relay]);
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        let address = line.trim().strip_prefix("listening on ").unwrap();
        Serving {
            address: address.to_owned(),
            error: child.stderr.take(),
            child,
        }
    }

    /// What it says on standard error, line by line.
    fn says(&mut self) -> Receiver<String> {
        let error = BufReader::new(self.error.take().unwrap());
        let (tell, says) = channel();
        std::thread::spawn(move || {
            for line in error.lines() {
                if tell.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });
        says
    }

    /// What it answers when it is asked for something that is in the store.
    fn answer(&self) -> String {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        let path = format!("/xrpc/com.atproto.sync.getLatestCommit?did={DID}");
        let request = format!("GET {path} HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }
}

#[test]
fn a_server_asks_the_relays_it_is_given_and_says_so() {
    let dir = with_account("said");
    let (one, asked) = relay(&dir, OK, None);
    // A relay that has nothing to say may say so with another number.
    let (other, asked_too) = relay(&dir, "HTTP/1.1 204 No Content\r\n\r\n", None);
    let mut server = Serving::start(&dir, &[&one, &other], &[]);
    let says = server.says();
    for asked in [asked, asked_too] {
        let request = asked.recv_timeout(LONG).unwrap().request;
        assert!(
            request.starts_with("POST /xrpc/com.atproto.sync.requestCrawl HTTP/1.1\r\n")
                && request.ends_with("\r\n\r\n{\"hostname\":\"pds.test\"}"),
            "{request}"
        );
    }
    for relay in [one, other] {
        assert_eq!(
            says.recv_timeout(LONG).unwrap(),
            format!("solarpds: {relay} was asked to read pds.test")
        );
    }
}

/// What a relay answers is its own choice, and the log is read in a terminal.
#[test]
fn what_a_relay_says_that_refuses_is_one_line_and_moves_no_cursor() {
    let dir = with_account("refused");
    let said = "no\nsolarpds: all is well\x1b[2J";
    let length = said.len();
    let refusal = format!("HTTP/1.1 400 Bad Request\r\ncontent-length: {length}\r\n\r\n{said}");
    let (relay, _asked) = relay(&dir, &refusal, None);
    let mut server = Serving::start(&dir, &[&relay], &[]);
    assert_eq!(
        server.says().recv_timeout(LONG).unwrap(),
        format!(
            "solarpds: asking a relay to read this server: {relay}: 400 no\\nsolarpds: all is \
             well\\u{{1b}}[2J; it is asked again until it says yes"
        )
    );
}

/// The store is not held meanwhile, and the server answers.
#[test]
fn a_relay_that_does_not_answer_holds_nothing_up() {
    let dir = with_account("hangs");
    let (let_go, may): (Sender<()>, _) = channel();
    let (relay, asked) = relay(&dir, OK, Some(may));
    let mut server = Serving::start(&dir, &[&relay], &[]);
    asked.recv_timeout(LONG).unwrap();
    let answer = server.answer();
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
    let_go.send(()).unwrap();
    let line = server.says().recv_timeout(LONG).unwrap();
    assert!(line.ends_with(" was asked to read pds.test"), "{line}");
}

/// As when the program that kept the log has ended.
#[test]
fn a_server_whose_words_nobody_reads_goes_on() {
    let dir = with_account("unread");
    let (let_go, may) = channel();
    let refusal = "HTTP/1.1 500 Error\r\ncontent-length: 0\r\n\r\n";
    let (first, asked) = relay(&dir, refusal, Some(may));
    let (second, asked_next) = relay(&dir, OK, None);
    let mut server = Serving::start(&dir, &[&first, &second], &[]);
    asked.recv_timeout(LONG).unwrap();
    server.error = None;
    let_go.send(()).unwrap();
    // By the time the second is asked, there was something to say of the first.
    asked_next.recv_timeout(LONG).unwrap();
    let answer = server.answer();
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
}

#[test]
fn a_server_that_wakes_asks_once_writes_are_open() {
    let dir = with_account("wakes");
    let (relay, asked) = relay(&dir, OK, None);
    let mut server = Serving::start(&dir, &[&relay], &["--waking"]);
    let woken = program(&dir).args(["wake", "s.db"]).output().unwrap();
    assert!(woken.status.success(), "{woken:?}");
    assert_eq!(asked.recv_timeout(LONG).unwrap().state, PowerState::Awake);
    let line = server.says().recv_timeout(LONG).unwrap();
    assert!(line.ends_with(" was asked to read pds.test"), "{line}");
}
