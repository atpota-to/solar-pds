//! What the tests of upkeep share: a store of a server called `here.test` with accounts whose
//! DIDs are at a strict PLC directory on this machine, and the program that serves it.
//! The directory can be made slow, or silent.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::TempDir;
use serde_json::Value as Json;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{By, Destination, Seen, Signed, Store, Terms};
use solarpds_testkit::plc::{Directory, How};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

/// A key of somebody's, by a number. The owner of every account here has the first.
pub fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[n; 32]).unwrap()
}

pub fn did_key(n: u8) -> String {
    key(n).public().to_did_key()
}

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

/// What a run of the program came to.
pub struct Ran {
    pub ok: bool,
    pub said: String,
}

impl Ran {
    fn of(output: &Output) -> Ran {
        Ran {
            ok: output.status.success(),
            said: format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        }
    }

    #[track_caller]
    pub fn done(self) -> String {
        assert!(self.ok, "{}", self.said);
        self.said
    }

    #[track_caller]
    pub fn stopped(self, saying: &[&str]) -> String {
        assert!(!self.ok, "it did not stop: {}", self.said);
        for words in saying {
            says(&self.said, words);
        }
        self.said
    }
}

#[track_caller]
pub fn says(said: &str, words: &str) {
    assert!(said.contains(words), "no {words:?} in:\n{said}");
}

#[track_caller]
pub fn says_not(said: &str, words: &str) {
    assert!(!said.contains(words), "{words:?} in:\n{said}");
}

/// Waits until this is so.
#[track_caller]
pub fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !is_so() {
        assert!(Instant::now() < end, "still not: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A directory that takes every question and answers a byte at a time, for ever.
pub fn dripping() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            std::thread::spawn(move || {
                let _ = stream.read(&mut [0; 4096]);
                let _ =
                    stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n[");
                while stream.write_all(b" ").is_ok() {
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
        }
    });
    url
}

/// An address on this machine at which nobody is.
pub fn nobody() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

pub struct Scene {
    pub dir: TempDir,
    pub plc: Directory,
    asked: Arc<Mutex<Vec<String>>>,
    slow: Arc<Mutex<Duration>>,
    posts: Arc<Mutex<How>>,
    reads: Arc<Mutex<How>>,
}

impl Scene {
    pub fn new(name: &str) -> Scene {
        let dir = TempDir::new(&format!("upkeep-{name}"));
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let slow = Arc::<Mutex<Duration>>::default();
        let (heard, wait) = (asked.clone(), slow.clone());
        let posts = Arc::new(Mutex::new(How::Usual));
        let reads = Arc::new(Mutex::new(How::Usual));
        let how = [reads.clone(), posts.clone()];
        let plc = Directory::start_with(move |_, request| {
            let line = format!("{} {}", request.method, request.path);
            heard.lock().unwrap().push(line);
            let wait = *wait.lock().unwrap();
            std::thread::sleep(wait);
            how[usize::from(request.is_post())].lock().unwrap().clone()
        });
        drop(Store::open(&dir.file("s.db")).unwrap());
        Scene {
            dir,
            plc,
            asked,
            slow,
            posts,
            reads,
        }
    }

    /// What the directory does from now on with the operations that it is sent.
    pub fn posts(&self, how: How) {
        *self.posts.lock().unwrap() = how;
    }

    /// The same with those that ask it something.
    pub fn reads(&self, how: How) {
        *self.reads.lock().unwrap() = how;
    }

    /// Each answer of the directory comes so much later from now on.
    pub fn slow(&self, by: Duration) {
        *self.slow.lock().unwrap() = by;
    }

    /// What the directory was asked since the last time that this was asked.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = program();
        command.current_dir(&self.dir.0).args(args);
        command
    }

    /// Runs the program, which is told of no directory.
    pub fn bare(&self, args: &[&str]) -> Ran {
        Ran::of(&self.command(args).output().unwrap())
    }

    /// Runs the program, which goes by the directory.
    pub fn run(&self, args: &[&str]) -> Ran {
        let mut all = args.to_vec();
        all.extend(["--plc", &self.plc.url]);
        self.bare(&all)
    }

    /// The same, with this typed where it asks.
    pub fn run_saying(&self, args: &[&str], answer: &str) -> Ran {
        let mut command = self.command(args);
        command.args(["--plc", &self.plc.url]).stdin(Stdio::piped());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        // It may have ended before.
        let _ = input.write_all(answer.as_bytes());
        drop(input);
        Ran::of(&child.wait_with_output().unwrap())
    }

    pub fn store(&self) -> Store {
        Store::open_existing(&self.dir.file("s.db")).unwrap()
    }

    /// Makes an account, with the owner's key above the store's.
    pub fn account(&self, handle: &str) -> String {
        let mine = did_key(1);
        let said = self
            .run(&[
                "create-account",
                "s.db",
                "--handle",
                handle,
                "--hostname",
                "here.test",
                "--any-handle",
                "--recovery-key",
                &mine,
            ])
            .done();
        let did = said
            .split_whitespace()
            .find(|word| word.starts_with("did:plc:"));
        did.unwrap().trim_end_matches(',').to_owned()
    }

    /// Accounts by the store alone, whose DIDs the directory has: many of them in a moment.
    pub fn accounts(&self, count: usize) -> Vec<String> {
        self.accounts_of(count, now())
    }

    /// The same as if they were made at this time.
    pub fn accounts_of(&self, count: usize, at: u64) -> Vec<String> {
        let store = self.store();
        let ours = store.plc_rotation_key().unwrap().public().to_did_key();
        (0..count)
            .map(|n| {
                let signing = key(100);
                let handle = format!("n{n}.example.org");
                let rotation = vec![did_key(1), ours.clone()];
                let state = State::new(rotation, &signing.public(), &handle, "https://here.test");
                let op = plc::sign(&state.operation(None), &key(1)).unwrap();
                let did = plc::did_for_genesis(&op).unwrap();
                self.plc.take(&did, &op);
                store.create_account(&did, &signing, at).unwrap();
                did
            })
            .collect()
    }

    /// The owner changes the DID with the key that ranks first.
    pub fn owner_does(&self, did: &str, change: impl FnOnce(&mut State)) {
        let mut state = self.plc.state(did);
        change(&mut state);
        let prev = plc::cid(self.plc.log(did).last().unwrap()).unwrap();
        let op = plc::sign(&state.operation(Some(&prev)), &key(1)).unwrap();
        self.plc.take(did, &op);
    }

    /// The account is at another server from now on, as its DID says.
    pub fn moves_away(&self, did: &str) {
        self.owner_does(did, |state| {
            state.services[0].1.endpoint = "https://there.test".into();
            for (_, key) in &mut state.verification_methods {
                *key = did_key(50);
            }
        });
    }

    /// Has the program serve the store by the directory.
    pub fn serve(&self) -> Server {
        self.serve_by(&self.plc.url)
    }

    /// The same by any directory.
    pub fn serve_by(&self, plc: &str) -> Server {
        Server::of(self, &["--plc", plc])
    }
}

/// The program while it serves. It is stopped when the test is done with it.
pub struct Server {
    child: Child,
    pub address: String,
    log: Arc<Mutex<String>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    pub fn of(scene: &Scene, more: &[&str]) -> Server {
        let mut args = vec!["serve", "s.db", "--hostname", "here.test"];
        args.extend(["--listen", "127.0.0.1:0"]);
        args.extend(more);
        let mut command = scene.command(&args);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let log = Arc::<Mutex<String>>::default();
        let (kept, from) = (log.clone(), child.stderr.take().unwrap());
        std::thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                kept.lock().unwrap().push_str(&(line + "\n"));
            }
        });
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        let address = line.trim().strip_prefix("listening on ");
        let address = address
            .unwrap_or_else(|| panic!("{line} {}", log.lock().unwrap()))
            .to_owned();
        Server {
            child,
            address,
            log,
        }
    }

    pub fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// Waits until its log has this.
    #[track_caller]
    pub fn says(&self, words: &str) {
        let end = Instant::now() + Duration::from_secs(60);
        while !self.log().contains(words) {
            assert!(Instant::now() < end, "no {words:?} in:\n{}", self.log());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Asks it something: the status, the head and the JSON of the answer.
    pub fn ask(&self, method: &str, path: &str, token: &str, body: &str) -> (u16, String, Json) {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: here.test\r\n");
        if !token.is_empty() {
            head += &format!("Authorization: Bearer {token}\r\n");
        }
        if !body.is_empty() {
            head += &format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            );
        }
        head += "Connection: close\r\n\r\n";
        stream.write_all((head + body).as_bytes()).unwrap();
        let mut got = String::new();
        stream.read_to_string(&mut got).unwrap();
        let (head, body) = got.split_once("\r\n\r\n").unwrap();
        (
            head[9..12].parse().unwrap(),
            head.to_ascii_lowercase(),
            serde_json::from_str(body).unwrap_or(Json::Null),
        )
    }

    pub fn get(&self, path: &str) -> (u16, Json) {
        let (status, _, said) = self.ask("GET", path, "", "");
        (status, said)
    }

    /// Signs somebody in, and gives both tokens.
    pub fn sign_in(&self, did: &str, password: &str) -> (String, String) {
        let body = serde_json::json!({"identifier": did, "password": password}).to_string();
        let path = "/xrpc/com.atproto.server.createSession";
        let (status, _, said) = self.ask("POST", path, "", &body);
        assert_eq!(status, 200, "{said}");
        let token = |name: &str| said[name].as_str().unwrap().to_owned();
        (token("accessJwt"), token("refreshJwt"))
    }

    /// Writes a post.
    pub fn post(&self, did: &str, token: &str) -> (u16, String, Json) {
        let body = serde_json::json!({
            "repo": did,
            "collection": "com.example.note",
            "record": {"$type": "com.example.note", "text": "hello"},
        });
        let path = "/xrpc/com.atproto.repo.createRecord";
        self.ask("POST", path, token, &body.to_string())
    }
}

/// An app password for an account.
pub fn app_password(store: &Store, did: &str) -> String {
    let account = store.account(did).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, now())
        .unwrap()
}

fn terms(scene: &Scene, to: Option<&str>) -> Terms {
    Terms {
        to: to.map(|to| Destination {
            address: to.into(),
            in_did: to.into(),
            server: "did:web:there.test".into(),
        }),
        handle: None,
        directory: scene.plc.url.clone(),
        recovery_keys: Vec::new(),
        drop_keys: Vec::new(),
        leave_missing_blobs: false,
        replace_posts: false,
        most: 1_000_000,
    }
}

/// Opens a door for an hour from then, and gives its pass.
pub fn open(scene: &Scene, did: &str, to: Option<&str>, at: u64) -> String {
    let store = scene.store();
    let (seen, _) = Seen::checked(did, &scene.plc.log(did)).unwrap();
    let before = store.before(did).unwrap();
    let opened = store.open_door(&before, &seen, &terms(scene, to), Some(1), false, at);
    opened.unwrap().1.unwrap()
}

/// Hands an operation out at a door out that has the DID name another server.
pub fn hand_out(scene: &Scene, did: &str) {
    let store = scene.store();
    let code = store.new_door_code(did, now()).unwrap();
    let log = scene.plc.log(did);
    let before = store.before(did).unwrap();
    let (seen, state) = Seen::checked(did, &log).unwrap();
    let mut state = state.unwrap();
    state.services[0].1.endpoint = "https://there.test".into();
    for (_, key) in &mut state.verification_methods {
        *key = did_key(9);
    }
    let prev = plc::cid(log.last().unwrap()).unwrap();
    let ours = store.plc_rotation_key().unwrap();
    let op = plc::sign(&state.operation(Some(&prev)), &ours).unwrap();
    let signed = Signed::checked(&log, &op).unwrap();
    store
        .keep(
            &before,
            &seen,
            &signed,
            By::LetOut(&code),
            &scene.plc.url,
            now(),
        )
        .unwrap();
}
