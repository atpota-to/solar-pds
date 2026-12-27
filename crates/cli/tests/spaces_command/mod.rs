//! Shared by the tests of `solarpds spaces`: the program, a PLC directory on
//! this machine that checks what it is sent and can be made to fail in every
//! way a real one can, and accounts as they were made before there were spaces.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::TempDir;
use solarpds_drisl::Value;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Account, Store};
use solarpds_testkit::plc::{Answer, Asked, Ledger, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output};
use std::sync::{Arc, Barrier, Mutex, MutexGuard};

/// The command to run the program with. When the tests are built for another
/// processor, `SOLARPDS_TEST_RUNNER` names the emulator to run it under.
pub fn program() -> Command {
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

pub fn solarpds(dir: &TempDir, args: &[&str]) -> Output {
    program().current_dir(&dir.0).args(args).output().unwrap()
}

pub fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// What it says when it succeeds.
pub fn fine(dir: &TempDir, args: &[&str]) -> String {
    let done = solarpds(dir, args);
    assert!(done.status.success(), "{args:?}: {}", text(&done));
    text(&done)
}

/// What it says when it does not.
pub fn refused(dir: &TempDir, args: &[&str]) -> String {
    let done = solarpds(dir, args);
    assert_eq!(done.status.code(), Some(1), "{args:?}: {}", text(&done));
    let said = String::from_utf8(done.stderr.clone()).unwrap();
    assert!(said.starts_with("solarpds: "), "{said}");
    text(&done)
}

pub fn now_micros() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    u64::try_from(now.unwrap().as_micros()).unwrap()
}

pub fn store(dir: &TempDir) -> Store {
    Store::open_existing(&dir.file("s.db")).unwrap()
}

pub fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[seed; 32]).unwrap()
}

/// What the directory does with an operation that is sent to it.
pub enum Post {
    /// Checks it as the real one does, and takes it or says no.
    Usual,
    /// Says this and takes nothing.
    Only(u16),
    /// Takes it, and says this.
    TakesAndSays(u16),
    /// Takes it, and the connection ends without a word.
    TakesAndHangsUp,
    /// Takes it, and goes on showing what was there before.
    TakesAndShowsTheOld,
    /// Is sent another by somebody else just before.
    SomebodyElseFirst(Value),
    /// Takes it, and then what this makes to come after it.
    Then(Box<dyn FnMut(&Value) -> Value + Send>),
    /// Does this first, and then as usual.
    Doing(Box<dyn FnMut() + Send>),
}

/// What it does when it is asked for a DID's operations.
pub enum Get {
    /// Gives them.
    Usual,
    /// Says this and gives nothing.
    Only(u16),
    /// Gives this in their place.
    Gives(Vec<u8>),
}

pub struct Inside {
    /// The operations it took.
    pub ledger: Ledger,
    pub post: Post,
    pub get: Get,
    /// How many operations it was sent, and how often it was asked.
    pub posts: usize,
    pub gets: usize,
    /// What it shows in the place of what it has.
    pub shows: Option<Vec<Value>>,
    /// The next two who ask for the operations wait for each other here.
    pub meet: Option<Arc<Barrier>>,
}

#[derive(Clone)]
pub struct Directory {
    pub url: String,
    inside: Arc<Mutex<Inside>>,
}

pub fn directory() -> Directory {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let directory = Directory {
        url: format!("http://{}", listener.local_addr().unwrap()),
        inside: Arc::new(Mutex::new(Inside {
            ledger: Ledger::default(),
            post: Post::Usual,
            get: Get::Usual,
            posts: 0,
            gets: 0,
            shows: None,
            meet: None,
        })),
    };
    let answering = directory.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let directory = answering.clone();
            std::thread::spawn(move || directory.answer(stream.unwrap()));
        }
    });
    directory
}

impl Directory {
    pub fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside.lock().unwrap()
    }

    pub fn log(&self, did: &str) -> Vec<Value> {
        self.inside().ledger.log(did)
    }

    /// What the DID is by the operations that were taken.
    pub fn state(&self, did: &str) -> State {
        self.inside().ledger.state(did).unwrap()
    }

    fn answer(&self, mut stream: TcpStream) {
        let Some(asked) = Asked::read(&mut stream) else {
            return;
        };
        let answer = if asked.is_post() {
            self.sent(&asked)
        } else {
            let meet = {
                let mut inside = self.inside();
                let meet = inside.meet.clone();
                if meet
                    .as_ref()
                    .is_some_and(|meet| Arc::strong_count(meet) > 2)
                {
                    inside.meet = None;
                }
                meet
            };
            if let Some(meet) = meet {
                meet.wait();
            }
            Some(self.asked(&asked))
        };
        if let Some(answer) = answer {
            answer.send(&mut stream);
        }
    }

    fn asked(&self, asked: &Asked) -> Answer {
        let mut inside = self.inside();
        inside.gets += 1;
        match (&inside.get, &inside.shows) {
            (Get::Only(status), _) => Answer::json(*status, "no"),
            (Get::Gives(bytes), _) => Answer::json(200, bytes.clone()),
            (Get::Usual, Some(log)) => Answer::json(200, json(&Value::Array(log.clone()))),
            (Get::Usual, None) => inside.usual(asked),
        }
    }

    /// Takes an operation, or not. Returns what to answer, if anything.
    fn sent(&self, asked: &Asked) -> Option<Answer> {
        let (did, op) = (asked.did(), asked.op());
        let said = |status| Answer::refusal(status, "as was said");
        let mut inside = self.inside();
        inside.posts += 1;
        let post = std::mem::replace(&mut inside.post, Post::Usual);
        match post {
            Post::Usual => {}
            Post::Only(status) => return Some(said(status)),
            Post::TakesAndSays(status) => {
                inside.take(did, op);
                return Some(said(status));
            }
            Post::TakesAndHangsUp => {
                inside.take(did, op);
                return None;
            }
            Post::TakesAndShowsTheOld => {
                inside.shows = Some(inside.ledger.log(did));
                inside.take(did, op);
                return Some(Answer::ok());
            }
            Post::SomebodyElseFirst(other) => inside.take(did, other),
            Post::Then(mut next) => {
                let after = next(&op);
                inside.take(did, op);
                inside.take(did, after);
                return Some(Answer::ok());
            }
            Post::Doing(mut first) => {
                drop(inside);
                first();
                inside = self.inside();
            }
        }
        Some(inside.usual(asked))
    }
}

impl Inside {
    /// Takes an operation, which has to be one that the reference takes.
    pub fn take(&mut self, did: &str, op: Value) {
        self.ledger.take_good(did, &op);
    }

    /// What the reference does and says.
    fn usual(&mut self, asked: &Asked) -> Answer {
        self.ledger.answer(&asked.method, &asked.path, &asked.body)
    }
}

/// An account with a `did:plc` as it was made before there were spaces.
pub struct Old {
    pub did: String,
    pub signing: SigningKey,
    /// The key of its owner's own, which comes before the store's.
    pub recovery: SigningKey,
}

/// Makes one, in the store and in the directory. `ours` is whether the store's
/// key is among the DID's rotation keys, and `named` a key for spaces that the
/// DID names, which is another server's.
pub fn old(
    dir: &TempDir,
    directory: &Directory,
    seed: u8,
    ours: bool,
    named: Option<&SigningKey>,
) -> Old {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let (signing, recovery) = (key(seed), key(seed ^ 0x80));
    let rotation = store.plc_rotation_key().unwrap();
    let mut keys = vec![recovery.public().to_did_key()];
    if ours {
        keys.push(rotation.public().to_did_key());
    }
    let handle = format!("a{seed}.example.com");
    let mut state = State::new(keys, &signing.public(), &handle, "https://pds.example.com");
    if let Some(named) = named {
        state = state.with_method("atproto_kem", &named.public());
    }
    let op = plc::sign(&state.operation(None), &recovery).unwrap();
    let did = plc::did_for_genesis(&op).unwrap();
    directory.inside().take(&did, op);
    let mut doc = Vec::new();
    assert!(plc::document(&did, &state).encode(&mut doc));
    store
        .keep_published_account(&did, &signing, None, Some(&handle), &doc, now_micros())
        .unwrap();
    Old {
        did,
        signing,
        recovery,
    }
}

/// An account's document, its handle, its key for spaces, and the last event
/// there was: what must not change when nothing is to.
pub type Stands = (Option<Vec<u8>>, Option<String>, Option<[u8; 32]>, i64);

pub fn stands(dir: &TempDir, did: &str) -> Stands {
    let store = store(dir);
    let account = the(&store, did);
    let last = store.event_range().unwrap().map_or(0, |(_, last)| last);
    (
        store.did_doc(&account).unwrap(),
        account.handle.clone(),
        store.kem_key(&account).unwrap(),
        last,
    )
}

pub fn the(store: &Store, did: &str) -> Account {
    store.account(did).unwrap().unwrap()
}

pub fn is_on(dir: &TempDir, did: &str) -> bool {
    let store = store(dir);
    store.spaces_on(&the(&store, did)).unwrap()
}

/// The public half of the key for spaces the store has, as a `did:key`.
pub fn kem_of(dir: &TempDir, did: &str) -> Option<String> {
    let store = store(dir);
    let secret = store.kem_key(&the(&store, did)).unwrap()?;
    let key = SigningKey::from_bytes(Curve::P256, &secret).unwrap();
    Some(key.public().to_did_key())
}

/// The names of the events after one of them.
pub fn events_after(dir: &TempDir, after: i64) -> Vec<String> {
    store(dir)
        .events_after(after, 100)
        .unwrap()
        .iter()
        .map(|(_, frame)| {
            let end = (1..frame.len().min(64))
                .find(|&n| Value::decode(&frame[..n]).is_ok())
                .unwrap();
            match Value::decode(&frame[..end]).unwrap().get("t") {
                Some(Value::Text(t)) => t.clone(),
                other => format!("{other:?}"),
            }
        })
        .collect()
}

/// A server that runs, and is stopped when the test is over, however it ends.
pub struct Running {
    child: std::process::Child,
    pub address: String,
    out: Box<dyn std::io::BufRead>,
}

/// Starts the server on the store in `dir`, and waits until it listens.
pub fn serve(dir: &TempDir, more: &[&str]) -> Running {
    serve_with(program(), dir, more)
}

/// The same with this program.
pub fn serve_with(mut program: Command, dir: &TempDir, more: &[&str]) -> Running {
    use std::io::BufRead;
    let mut child = program
        .current_dir(&dir.0)
        .args(["serve", "s.db", "--hostname", "pds.example.com", "--listen"])
        .arg("127.0.0.1:0")
        .args(more)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // No more is read than the line that is waited for.
    let out = child.stdout.take().unwrap();
    let out = Box::new(std::io::BufReader::with_capacity(1, out));
    // Held from here on, so that it is stopped if the line is not what it
    // should be.
    let mut running = Running {
        child,
        address: String::new(),
        out,
    };
    let mut first = String::new();
    running.out.read_line(&mut first).unwrap();
    running.address = first
        .trim()
        .strip_prefix("listening on ")
        .unwrap()
        .to_owned();
    running
}

impl Running {
    /// Lets go of what it says: whoever reads it is gone from now on.
    pub fn hang_up(&mut self) {
        let nothing = std::fs::File::open("/dev/null").unwrap();
        self.out = Box::new(std::io::BufReader::new(nothing));
    }

    /// The body of an answer to a GET.
    pub fn get(&self, path: &str) -> String {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: pds.example.com\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer.split_once("\r\n\r\n").unwrap().1.to_owned()
    }

    /// Stops it, and gives what it said after its first line: on standard
    /// output, and on standard error.
    pub fn stop(mut self) -> (String, String) {
        // Whatever it says at its start has been said once it answers.
        self.get("/xrpc/_health");
        self.child.kill().unwrap();
        let (mut out, mut err) = (String::new(), String::new());
        self.out.read_to_string(&mut out).unwrap();
        let mut stderr = self.child.stderr.take().unwrap();
        stderr.read_to_string(&mut err).unwrap();
        (out, err)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A subscriber to the firehose, from now on.
pub struct Firehose(TcpStream);

impl Running {
    pub fn firehose(&self) -> Firehose {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(20)))
            .unwrap();
        write!(
            stream,
            "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: pds.example.com\r\n\
             Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        assert!(head.starts_with(b"HTTP/1.1 101"));
        Firehose(stream)
    }
}

impl Firehose {
    /// The next message that is not a ping.
    pub fn next(&mut self) -> Vec<u8> {
        loop {
            let mut head = [0; 2];
            self.0.read_exact(&mut head).unwrap();
            let length = match head[1] & 0x7f {
                126 => {
                    let mut length = [0; 2];
                    self.0.read_exact(&mut length).unwrap();
                    usize::from(u16::from_be_bytes(length))
                }
                127 => {
                    let mut length = [0; 8];
                    self.0.read_exact(&mut length).unwrap();
                    usize::try_from(u64::from_be_bytes(length)).unwrap()
                }
                short => usize::from(short),
            };
            let mut message = vec![0; length];
            self.0.read_exact(&mut message).unwrap();
            if head[0] & 0x0f == 2 {
                return message;
            }
        }
    }
}
