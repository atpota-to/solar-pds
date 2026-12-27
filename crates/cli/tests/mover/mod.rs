//! What the tests of moving with spaces share: a PLC directory and other PDSs
//! on this machine, and the program that moves an account between them.
//!
//! Each PDS keeps its accounts in a store of its own, so that what one is sent
//! is checked as a server checks it, and what comes back is what was kept. Over
//! HTTP it answers as the reference does, one request a connection, and any of
//! its answers can be given another by a test. In one thing it is one of these
//! servers and not the reference until a test says otherwise: the archive of a
//! space says who was taken out of its writers. See [`Says`].

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::TempDir;
use serde_json::{Value as Json, json};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::PublicKey;
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};
use solarpds_space::{Access, CredentialUse, Decision, Member, Policy};
use solarpds_store::space::{SpaceWrite, archive_head};
use solarpds_store::{Account, BlobAdded, ImportOptions, Store};
use solarpds_syntax::{Did, RepoPath, SpaceRef, Tid};
use solarpds_testkit::plc::Ledger;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

pub const NOTE: &str = "com.example.note";
/// An authority whose server is none of those here.
pub const FAR: &str = "did:plc:farfarfarfarfarfarfarfar";

/// When an account that is made for one that moves in has its empty repo from.
const LONG_AGO: u64 = 1_600_000_000_000_000;

/// The time in microseconds.
pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

pub fn space(uri: &str) -> SpaceRef<'_> {
    SpaceRef::new(uri).unwrap()
}

pub fn room(authority: &str, key: &str) -> String {
    format!("at:space/{authority}/com.example.room/{key}")
}

// ── The program ──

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

/// The program with these words, to be started by whoever asks.
pub fn solarpds(dir: &TempDir, args: &[&str]) -> Command {
    let mut command = program();
    command.current_dir(&dir.0).args(args);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

/// What a run of the program came to.
pub struct Ran {
    pub ok: bool,
    pub said: String,
}

impl Ran {
    /// What a run came to. Whatever that is, it has not shown the password that it was given.
    #[track_caller]
    pub fn of(output: &Output) -> Ran {
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!said.contains("the-password"), "{said}");
        Ran {
            ok: output.status.success(),
            said,
        }
    }

    /// It did what it was asked. Gives what it said.
    #[track_caller]
    pub fn done(self) -> String {
        assert!(self.ok, "{}", self.said);
        self.said
    }

    /// It stopped, and said each of these.
    #[track_caller]
    pub fn stopped(self, saying: &[&str]) -> String {
        assert!(!self.ok, "it did not stop: {}", self.said);
        assert!(!self.said.contains(".. "), "{}", self.said);
        for words in saying {
            assert!(self.said.contains(words), "no {words:?} in:\n{}", self.said);
        }
        self.said
    }
}

/// Holds that something was said.
#[track_caller]
pub fn says(said: &str, words: &str) {
    assert!(said.contains(words), "no {words:?} in:\n{said}");
}

// ── A server on this machine ──

/// A request as a server here sees it.
#[derive(Clone)]
pub struct Req {
    pub method: String,
    /// The method's name, or for the directory the path.
    pub nsid: String,
    pub query: BTreeMap<String, String>,
    /// The headers, by their names in small letters.
    pub headers: BTreeMap<String, String>,
    /// Whom the token is for: a session's token here is the account's DID.
    pub who: String,
    pub body: Vec<u8>,
}

impl Req {
    pub fn asked(&self, name: &str) -> &str {
        self.query.get(name).map_or("", String::as_str)
    }

    /// A header, or nothing if it has none of that name.
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }

    fn json(&self) -> Json {
        serde_json::from_slice(&self.body).unwrap()
    }
}

/// An answer.
#[derive(Clone)]
pub struct Reply {
    pub status: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
    /// How many bytes of it are sent before the connection is closed, if not
    /// all of them.
    pub cut: Option<usize>,
    /// Whether the connection is then held open instead.
    pub hang: bool,
    /// In how many seconds it is to be asked again, if it says so.
    pub again: Option<u32>,
}

impl Reply {
    pub fn of(status: u16, kind: &'static str, body: Vec<u8>) -> Reply {
        Reply {
            status,
            kind,
            body,
            cut: None,
            hang: false,
            again: None,
        }
    }

    pub fn json(body: &Json) -> Reply {
        Reply::of(200, "application/json", body.to_string().into_bytes())
    }

    pub fn error(status: u16, name: &str, message: &str) -> Reply {
        let body = json!({"error": name, "message": message});
        Reply::of(status, "application/json", body.to_string().into_bytes())
    }

    pub fn nothing() -> Reply {
        Reply::of(200, "text/plain", Vec::new())
    }

    fn star(body: Vec<u8>) -> Reply {
        Reply::of(200, "application/vnd.dasl.star", body)
    }

    /// The same, broken off after so many bytes.
    pub fn cut(mut self, after: usize) -> Reply {
        self.cut = Some(after);
        self
    }

    /// That this was asked too much, and when to ask again.
    pub fn too_much(again: Option<u32>) -> Reply {
        let mut reply = Reply::error(429, "RateLimitExceeded", "Rate Limit Exceeded");
        reply.again = again;
        reply
    }

    /// The same, and nothing more after so many bytes.
    pub fn hanging(mut self, after: usize) -> Reply {
        self.cut = Some(after);
        self.hang = true;
        self
    }
}

/// What a test has a server say in the place of what it would: `None` for that.
pub type Twist = Box<dyn FnMut(&Req) -> Option<Reply> + Send>;

type Handler = Arc<dyn Fn(&Req) -> Reply + Send + Sync>;

fn decoded(text: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next().unwrap(), bytes.next().unwrap()];
            let hex = std::str::from_utf8(&hex).unwrap().to_owned();
            out.push(u8::from_str_radix(&hex, 16).unwrap());
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).unwrap()
}

/// Reads one request; `None` if it breaks off.
fn read_request(stream: &mut TcpStream) -> Option<Req> {
    let mut got = Vec::new();
    let mut piece = [0u8; 65536];
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut piece).ok().filter(|n| *n != 0)?;
        got.extend_from_slice(&piece[..n]);
    };
    let head = String::from_utf8(got[..end].to_vec()).unwrap();
    let headers: BTreeMap<String, String> = head
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length = headers.get("content-length");
    let length: usize = length.map_or(0, |v| v.parse().unwrap());
    let mut body = got[end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut piece).ok().filter(|n| *n != 0)?;
        body.extend_from_slice(&piece[..n]);
    }
    let mut words = head.split(' ');
    let method = words.next().unwrap().to_owned();
    let target = words.next().unwrap();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), decoded(value)))
        .collect();
    Some(Req {
        method,
        nsid: path.trim_start_matches("/xrpc/").to_owned(),
        query,
        who: headers
            .get("authorization")
            .and_then(|v| v.strip_prefix("Bearer ").map(str::to_owned))
            .unwrap_or_default(),
        headers,
        body,
    })
}

/// Answers whoever connects, each in a thread, as long as the test runs.
fn serve(listener: TcpListener, handler: Handler) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let handler = handler.clone();
            std::thread::spawn(move || {
                let Some(req) = read_request(&mut stream) else {
                    return;
                };
                let reply = handler(&req);
                let sent = reply.cut.unwrap_or(reply.body.len()).min(reply.body.len());
                // One that hangs before its first byte says nothing at all: the
                // head of an answer with no body is all of it.
                if !(reply.hang && sent == 0) {
                    let again = reply.again.map(|after| format!("retry-after: {after}\r\n"));
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {} X\r\n{}content-type: {}\r\ncontent-length: {}\r\nconnection: \
                         close\r\n\r\n",
                        reply.status,
                        again.unwrap_or_default(),
                        reply.kind,
                        reply.body.len()
                    );
                    let _ = stream.write_all(&reply.body[..sent]);
                }
                if reply.hang {
                    // Until the one who asked is gone.
                    let _ = stream.read(&mut [0u8; 1]);
                }
                let _ = stream.shutdown(Shutdown::Both);
            });
        }
    });
}

// ── The PLC directory ──

/// A PLC directory: it judges what it is sent as the reference does, and gives it back.
#[derive(Clone)]
pub struct Directory {
    pub url: String,
    ledger: Arc<Mutex<Ledger>>,
    twist: Arc<Mutex<Option<Twist>>>,
}

impl Directory {
    pub fn start() -> Directory {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let here = Directory {
            url: format!("http://{}", listener.local_addr().unwrap()),
            ledger: Arc::default(),
            twist: Arc::default(),
        };
        let at = here.clone();
        serve(
            listener,
            Arc::new(move |req| {
                let twisted = at.twist.lock().unwrap().as_mut().and_then(|t| t(req));
                twisted.unwrap_or_else(|| at.answer(req))
            }),
        );
        here
    }

    /// Answers as the reference does.
    pub fn answer(&self, req: &Req) -> Reply {
        let answer = self.ledger().answer(&req.method, &req.nsid, &req.body);
        Reply::of(answer.status, answer.kind, answer.body)
    }

    /// What it has taken, and its clock, held for as long as the test looks at it.
    pub fn ledger(&self) -> MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap()
    }

    /// Takes an operation, which has to be one that the reference takes.
    pub fn take(&self, did: &str, op: Value) {
        self.ledger().take_good(did, &op);
    }

    /// A DID's operations, without those that others have undone.
    pub fn log(&self, did: &str) -> Vec<Value> {
        self.ledger().log(did)
    }

    /// What a DID's last operation says.
    pub fn state(&self, did: &str) -> plc::State {
        plc::state_of(self.log(did).last().unwrap()).unwrap()
    }

    /// The key a DID has by a name.
    pub fn key(&self, did: &str, name: &str) -> Option<String> {
        let state = self.state(did);
        let mut keys = state.verification_methods.into_iter();
        keys.find(|(n, _)| n == name).map(|(_, key)| key)
    }

    /// Where a DID says its account is.
    pub fn endpoint(&self, did: &str) -> String {
        self.state(did).services[0].1.endpoint.clone()
    }

    pub fn twist(&self, twist: impl FnMut(&Req) -> Option<Reply> + Send + 'static) {
        *self.twist.lock().unwrap() = Some(Box::new(twist));
    }

    pub fn straight(&self) {
        *self.twist.lock().unwrap() = None;
    }
}

fn text(value: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    assert!(value.encode(&mut bytes));
    let mut out = Vec::new();
    solarpds_drisl::to_json(&bytes, &mut out).unwrap();
    out
}

// ── Another PDS ──

/// How a server says who was taken out of a space's writers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Says {
    /// In an archive of the space, as one of these servers does, and to whoever
    /// follows the space.
    #[default]
    InTheArchive,
    /// To whoever follows the space, as the reference does. It passes over what an
    /// archive says of it, and forgets what it knew of it itself when one comes.
    ToFollowers,
    /// Not at all: as the reference, but that it does not answer who follows the
    /// space when they ask for its writers.
    Nowhere,
}

/// A PDS on this machine.
#[derive(Clone)]
pub struct Pds {
    pub url: String,
    /// Its store's file.
    pub db: PathBuf,
    directory: Directory,
    asked: Arc<Mutex<Vec<String>>>,
    twist: Arc<Mutex<Option<Twist>>>,
    /// Held while a request is answered, so that a test's look at the store
    /// comes before one or after it.
    turn: Arc<Mutex<()>>,
    says: Arc<Mutex<Says>>,
    /// What those who follow a space were given to read it with: for each the key
    /// that it names and the space.
    credentials: Arc<Mutex<Vec<(String, String)>>>,
}

impl Pds {
    pub fn start(dir: &TempDir, name: &str, directory: &Directory) -> Pds {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let here = Pds {
            url: format!("http://{}", listener.local_addr().unwrap()),
            db: dir.file(&format!("{name}.db")),
            directory: directory.clone(),
            asked: Arc::default(),
            twist: Arc::default(),
            turn: Arc::default(),
            says: Arc::default(),
            credentials: Arc::default(),
        };
        drop(Store::open(&here.db).unwrap());
        let at = here.clone();
        serve(
            listener,
            Arc::new(move |req| {
                at.asked.lock().unwrap().push(req.nsid.clone());
                let twisted = at.twist.lock().unwrap().as_mut().and_then(|t| t(req));
                twisted.unwrap_or_else(|| {
                    let _turn = at.turn.lock().unwrap();
                    at.answer(req)
                })
            }),
        );
        here
    }

    /// Has it say something else from now on, where `twist` says what.
    pub fn twist(&self, twist: impl FnMut(&Req) -> Option<Reply> + Send + 'static) {
        *self.twist.lock().unwrap() = Some(Box::new(twist));
    }

    /// Has it answer as it would again.
    pub fn straight(&self) {
        *self.twist.lock().unwrap() = None;
    }

    /// Makes it one from before spaces, which answers so to what it does not
    /// know.
    pub fn before_spaces(&self, unknown: &Reply) {
        let unknown = unknown.clone();
        self.twist(move |req| {
            let of_spaces = req.nsid.starts_with("com.atproto.space.");
            of_spaces.then(|| unknown.clone())
        });
    }

    /// Has it say so who was taken out of a space's writers from now on.
    pub fn says(&self, how: Says) {
        *self.says.lock().unwrap() = how;
    }

    fn how_it_says(&self) -> Says {
        *self.says.lock().unwrap()
    }

    /// How often it has been asked for a method since the last time.
    pub fn asked(&self, nsid: &str) -> usize {
        let mut asked = self.asked.lock().unwrap();
        let before = asked.len();
        asked.retain(|a| a != nsid);
        before - asked.len()
    }

    pub fn store(&self) -> Store {
        Store::open(&self.db).unwrap()
    }

    /// What it would answer, for a twist that changes some of it.
    pub fn answer(&self, req: &Req) -> Reply {
        let mut store = self.store();
        let by = |name: &str| {
            store
                .account(name)
                .unwrap()
                .or_else(|| store.account_by_handle(name).unwrap())
        };
        let refused =
            |e: &dyn std::fmt::Display| Reply::error(400, "InvalidRequest", &e.to_string());
        match req.nsid.as_str() {
            "com.atproto.server.describeServer" => {
                return Reply::json(
                    &json!({"did": "did:web:pds.test", "availableUserDomains": []}),
                );
            }
            "com.atproto.server.createSession" => {
                let name = req.json()["identifier"].as_str().unwrap().to_owned();
                return match by(&name) {
                    // Whether it is active there, as the reference and this server say.
                    Some(account) => Reply::json(&json!({
                        "did": account.did, "handle": "mover.test",
                        "accessJwt": account.did, "refreshJwt": "refresh",
                        "active": active(&store, &account.did) == Some(true),
                    })),
                    None => Reply::error(
                        401,
                        "AuthenticationRequired",
                        "Invalid identifier or password",
                    ),
                };
            }
            // With an empty repo from long ago, and deactivated: the one that is
            // brought is newer.
            "com.atproto.server.createAccount" => {
                let did = req.json()["did"].as_str().unwrap().to_owned();
                if store.account(&did).unwrap().is_some() {
                    return Reply::error(400, "InvalidRequest", "Account already exists");
                }
                // No two servers have the same key for an account.
                let own = solarpds_drisl::Cid::of_raw(self.url.as_bytes());
                let own: [u8; 32] = own.as_bytes()[4..].try_into().unwrap();
                let key = SigningKey::from_bytes(Curve::K256, &own).unwrap();
                let state = self.directory.state(&did);
                let mut doc = Vec::new();
                assert!(plc::document(&did, &state).encode(&mut doc));
                store
                    .keep_published_account(&did, &key, Some(&[0x33; 32]), None, &doc, LONG_AGO)
                    .unwrap();
                store.deactivate(&did, LONG_AGO).unwrap();
                return Reply::json(&json!({
                    "did": did, "handle": "mover.test", "accessJwt": did, "refreshJwt": "refresh",
                }));
            }
            "com.atproto.repo.importRepo" => {
                let options = ImportOptions {
                    expect_did: Some(&req.who),
                    deactivated: true,
                    ..ImportOptions::default()
                };
                return match store.replace_repo(&mut &req.body[..], &options) {
                    Ok(_) => Reply::nothing(),
                    Err(e) => refused(&e),
                };
            }
            "com.atproto.space.authorizeSpaceSync" | "com.atproto.space.listWriters" => {
                return self.answer_follower(req, &store);
            }
            _ => {}
        }
        let Some(account) = by(if req.who.is_empty() {
            req.asked("did")
        } else {
            &req.who
        }) else {
            return Reply::error(400, "AccountNotFound", "No such account.");
        };
        self.answer_account(req, &mut store, &account)
    }

    /// The answers to what is asked of one account.
    fn answer_account(&self, req: &Req, store: &mut Store, account: &Account) -> Reply {
        let did = account.did.as_str();
        let refused =
            |e: &dyn std::fmt::Display| Reply::error(400, "InvalidRequest", &e.to_string());
        match req.nsid.as_str() {
            "com.atproto.sync.getLatestCommit" => Reply::json(
                &json!({"cid": account.commit.to_string(), "rev": account.rev.to_string()}),
            ),
            "com.atproto.sync.getRepoStatus" => {
                Reply::json(&json!({"did": did, "active": active(store, did) == Some(true)}))
            }
            "com.atproto.sync.getRepo" => {
                let since = match req.asked("since") {
                    "" => None,
                    since => Some(Tid::parse(since).unwrap()),
                };
                let mut car = Vec::new();
                let mut export = store.export_start(account, since);
                while store.export_next(&mut export, &mut car, 1 << 20).unwrap() {}
                Reply::of(200, "application/vnd.ipld.car", car)
            }
            "com.atproto.sync.getBlob" => {
                let cid = Cid::parse(req.asked("cid")).unwrap();
                match store.blob(account, &cid).unwrap() {
                    Some(blob) => Reply::of(200, "image/png", std::fs::read(blob.path).unwrap()),
                    None => Reply::error(400, "BlobNotFound", "Blob not found"),
                }
            }
            "app.bsky.actor.getPreferences" => {
                let kept = store.preferences(account).unwrap();
                let list = kept.map_or(Value::Array(Vec::new()), |b| Value::decode(&b).unwrap());
                let list: Json = serde_json::from_slice(&text(&list)).unwrap();
                Reply::json(&json!({"preferences": list}))
            }
            "app.bsky.actor.putPreferences" => {
                let body = solarpds_drisl::from_json(&req.body).unwrap();
                let mut kept = Vec::new();
                assert!(body.get("preferences").unwrap().encode(&mut kept));
                // Whoever sends them to an account that is not active yet brings it here.
                if store.account_status(account).unwrap().is_none() {
                    store.set_preferences(account, &kept).unwrap();
                } else {
                    store.bring_preferences(account, &kept).unwrap();
                }
                Reply::nothing()
            }
            "com.atproto.identity.requestPlcOperationSignature" => Reply::nothing(),
            "com.atproto.identity.signPlcOperation" => {
                let wanted = solarpds_drisl::from_json(&req.body).unwrap();
                let log = self.directory.log(did);
                let prev = plc::cid(log.last().unwrap()).unwrap();
                let op = plc::state_of(&wanted).unwrap().operation(Some(&prev));
                let op = plc::sign(&op, &store.plc_rotation_key().unwrap()).unwrap();
                let op: Json = serde_json::from_slice(&text(&op)).unwrap();
                Reply::json(&json!({"operation": op}))
            }
            "com.atproto.server.deactivateAccount" => {
                store.deactivate(did, now()).unwrap();
                Reply::nothing()
            }
            // It looks at the identity again, as every server does then.
            "com.atproto.server.activateAccount" => {
                let mut doc = Vec::new();
                assert!(plc::document(did, &self.directory.state(did)).encode(&mut doc));
                store
                    .activate_as(did, Some("mover.test"), &doc, now())
                    .unwrap();
                Reply::nothing()
            }
            "com.atproto.repo.listMissingBlobs" => {
                let missing = store.missing_blobs(account).unwrap();
                let missing: Vec<Json> = missing
                    .iter()
                    .map(|cid| json!({"cid": cid.to_string(), "recordUri": "at://x/y/z"}))
                    .collect();
                Reply::json(&json!({"blobs": missing}))
            }
            "com.atproto.repo.uploadBlob" => {
                match store.upload_blob(account, &mut &req.body[..], "image/png", now()) {
                    Ok(BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) => {
                        Reply::json(&json!({"blob": {
                            "$type": "blob", "ref": {"$link": info.cid.to_string()},
                            "mimeType": info.mime, "size": info.size,
                        }}))
                    }
                    Err(e) => refused(&e),
                }
            }
            "com.atproto.identity.getRecommendedDidCredentials" => {
                // A move that was stopped may have left the account without the one or
                // the other.
                if store.signing_key_public(account).unwrap().is_none() {
                    let key = SigningKey::from_bytes(Curve::K256, &[0x44; 32]).unwrap();
                    store.set_signing_key(&account.did, &key).unwrap();
                }
                let kem = store.kem_key_or(account, &[0x43; 32]).unwrap();
                let kem = SigningKey::from_bytes(Curve::P256, &kem).unwrap().public();
                Reply::json(&json!({
                    "rotationKeys": [store.plc_rotation_key().unwrap().public().to_did_key()],
                    "alsoKnownAs": ["at://mover.test"],
                    "verificationMethods": {
                        "atproto":
                            store.signing_key_public(account).unwrap().unwrap().to_did_key(),
                        "atproto_kem": kem.to_did_key(),
                    },
                    "services": {"atproto_pds": {
                        "type": "AtprotoPersonalDataServer", "endpoint": self.url,
                    }},
                }))
            }
            _ => self.answer_spaces(req, store, account),
        }
    }

    /// The answers to somebody who follows a space, whoever they are: they are let in
    /// by a token of the account that they follow it for, and read with what they are
    /// given then.
    fn answer_follower(&self, req: &Req, store: &Store) -> Reply {
        let none = || Reply::error(400, "SpaceNotFound", "Space not found");
        let refused = |name: &str, why: &str| Reply::error(401, name, why);
        let asks = req.nsid == "com.atproto.space.authorizeSpaceSync";
        if !asks && self.how_it_says() == Says::Nowhere {
            return Reply::error(501, "MethodNotImplemented", "Method Not Implemented");
        }
        let body = if asks { req.json() } else { Json::Null };
        let named = match body["space"].as_str() {
            Some(named) => named.to_owned(),
            None => req.asked("space").to_owned(),
        };
        let authority = space(&named).authority();
        if !asks {
            let headers = CredentialUse {
                authorization: req.header("authorization"),
                audience: req.header("atproto-space-audience"),
                signature_input: req.header("signature-input"),
                signature: req.header("signature"),
            };
            let given = self.credentials.lock().unwrap();
            let shown = headers
                .authorization
                .strip_prefix("Atproto-Space-Credential credential-")
                .and_then(|n| given.get(n.parse::<usize>().ok()?));
            let Some((key, of)) = shown else {
                return refused("AuthenticationRequired", "no such credential");
            };
            if let Err(why) = headers.check(&PublicKey::from_did_key(key).unwrap(), signed) {
                return refused("BadSpaceSignature", &why.to_string());
            }
            if *of != named || headers.audience != authority.as_str() {
                return refused("InvalidToken", "it is for another space or account");
            }
        }
        match active(store, authority.as_str()) {
            None => return none(),
            Some(false) => {
                let why = format!("Repo has been deactivated: {}", authority.as_str());
                return Reply::error(400, "RepoDeactivated", &why);
            }
            Some(true) => {}
        }
        let Some(hosted) = store.hosted_space(space(&named)).unwrap() else {
            return none();
        };
        // A session's token here is a DID, and so is this one.
        let who = body["delegationToken"].as_str();
        let who = who.map(|did| Did::new(did).unwrap());
        let Some(policy) = hosted.policy() else {
            return if store.space_tells_deleted(&hosted, who, now()).unwrap() {
                Reply::error(400, "SpaceDeleted", "Space has been deleted")
            } else {
                none()
            };
        };
        if asks {
            // Nobody but the account itself is ever here to be told.
            if policy.may(authority, who, None, Access::Read) != Decision::Yes {
                return none();
            }
            let key = body["credentialKey"].as_str().unwrap().to_owned();
            assert!(matches!(
                PublicKey::from_did_key(&key),
                Ok(PublicKey::P256(_))
            ));
            let mut given = self.credentials.lock().unwrap();
            given.push((key, named));
            let mut answer = json!({"credential": format!("credential-{}", given.len() - 1)});
            if let Some(rev) = hosted.rev {
                answer["spaceRev"] = json!(rev.to_string());
            }
            return Reply::json(&answer);
        }
        // A page of whoever is or was in the set, by when each was last heard of. Each
        // that has something in it names the next.
        let limit = match req.asked("limit") {
            "" => 100,
            limit => limit.parse::<usize>().unwrap().clamp(1, 1000),
        };
        let after = Some(req.asked("cursor")).filter(|c| !c.is_empty());
        let after = after.map(|cursor| Tid::parse(cursor).unwrap());
        let mut repos = Vec::new();
        store
            .space_writers(&hosted, after, &mut |writer| {
                repos.push(if writer.removed {
                    json!({
                        "$type": "com.atproto.space.defs#repoRemoved",
                        "repo": writer.did, "spaceRev": writer.space_rev.to_string(),
                    })
                } else {
                    json!({
                        "$type": "com.atproto.space.defs#repoWrite",
                        "repo": writer.did, "spaceRev": writer.space_rev.to_string(),
                        "repoRev": writer.repo_rev.to_string(),
                        "data": {"$bytes": base64(&writer.data)},
                    })
                });
                repos.len() < limit
            })
            .unwrap();
        let mut page = json!({"repos": repos});
        if let Some(last) = repos.last() {
            page["cursor"] = last["spaceRev"].clone();
        }
        Reply::json(&page)
    }

    /// Lets go of whoever was taken out of a space's writers here.
    fn forget_taken_out(&self, uri: &str) {
        let db = rusqlite::Connection::open(&self.db).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(10)).unwrap();
        // A store that has never had a space has no table for them.
        let tables = "SELECT count(*) FROM sqlite_master WHERE name = 'space_writer'";
        let there: i64 = db.query_row(tables, [], |row| row.get(0)).unwrap();
        if there == 1 {
            let forget = "DELETE FROM space_writer WHERE removed IS NOT NULL
                          AND space = (SELECT id FROM space WHERE uri = ?1)";
            db.execute(forget, [uri]).unwrap();
        }
    }

    /// The answers of a server that has spaces.
    fn answer_spaces(&self, req: &Req, store: &mut Store, account: &Account) -> Reply {
        let refused =
            |e: &dyn std::fmt::Display| Reply::error(400, "InvalidRequest", &e.to_string());
        let named = req.asked("space").to_owned();
        let none = || Reply::error(400, "SpaceNotFound", "Space not found");
        match req.nsid.as_str() {
            "com.atproto.space.listSpaces" => {
                let limit: usize = req.asked("limit").parse().unwrap_or(50);
                let mut uris = Vec::new();
                let after = Some(req.asked("cursor")).filter(|c| !c.is_empty());
                store
                    .spaces_of(account, None, None, after, &mut |uri| {
                        uris.push(uri.to_owned());
                        uris.len() < limit
                    })
                    .unwrap();
                let spaces: Vec<Json> = uris
                    .iter()
                    .map(|uri| match store.space_head(account, space(uri)).unwrap() {
                        Some(head) => json!({
                            "space": uri, "repoRev": head.rev.to_string(),
                            "data": {"$bytes": base64(&head.data)},
                        }),
                        None => json!({"space": uri}),
                    })
                    .collect();
                let mut page = json!({"spaces": spaces});
                if uris.len() == limit {
                    page["cursor"] = json!(uris.last().unwrap());
                }
                Reply::json(&page)
            }
            "com.atproto.space.getLatestCommit" => {
                match store.space_head(account, space(&named)).unwrap() {
                    Some(head) => Reply::json(&json!({"commit": {
                        "ver": 1, "repo": account.did, "space": named,
                        "rev": head.rev.to_string(), "data": {"$bytes": base64(&head.data)},
                    }})),
                    None => Reply::error(400, "RepoNotFound", "Could not find repo for space"),
                }
            }
            "com.atproto.space.getRepo" => {
                let mut star = Vec::new();
                match store
                    .space_export_repo(account, space(&named), &mut star)
                    .unwrap()
                {
                    Some(_) => Reply::star(star),
                    None => Reply::error(400, "RepoNotFound", "Could not find repo for space"),
                }
            }
            "com.atproto.space.getBlob" => {
                let cid = Cid::parse(req.asked("cid")).unwrap();
                let head = store.space_head(account, space(&named)).unwrap().unwrap();
                match store.space_blob(&head, &cid).unwrap() {
                    Some(blob) => Reply::of(200, "image/png", std::fs::read(blob.path).unwrap()),
                    None => Reply::error(400, "BlobNotFound", "Blob not found"),
                }
            }
            "com.atproto.space.getDelegationToken" => Reply::json(&json!({"token": account.did})),
            "com.atproto.space.exportSpaceMeta" => {
                let mut star = Vec::new();
                match store.hosted_space(space(&named)).unwrap() {
                    Some(hosted) if hosted.policy().is_some() => {
                        store.space_meta_export(&hosted, &mut star).unwrap();
                        if self.how_it_says() != Says::InTheArchive {
                            star = without_taken_out(&star);
                        }
                        Reply::star(star)
                    }
                    _ => none(),
                }
            }
            "com.atproto.space.importSpaceMeta" => {
                let mut uri = None;
                let mut reader = solarpds_space::meta::Reader::new();
                reader.feed(&req.body);
                if let Ok(Some(solarpds_space::meta::Entry::Space(of))) = reader.next() {
                    uri = Some(of.as_str().to_owned());
                }
                let uri = uri.unwrap();
                let mut archive = req.body.clone();
                if self.how_it_says() != Says::InTheArchive {
                    archive = without_taken_out(&archive);
                    self.forget_taken_out(&uri);
                }
                match store.space_meta_import(account, space(&uri), &mut &archive[..], now()) {
                    Ok(_) => Reply::nothing(),
                    Err(e) => refused(&e),
                }
            }
            "com.atproto.space.importRepo" => {
                let head = archive_head(&mut &req.body[..]).unwrap();
                match store.space_import_repo(
                    account,
                    space(&head.space),
                    &mut &req.body[..],
                    now(),
                ) {
                    Ok(_) => Reply::nothing(),
                    Err(e) => refused(&e),
                }
            }
            "com.atproto.space.deleteSpace" => {
                let uri = req.json()["space"].as_str().unwrap().to_owned();
                match store.hosted_space(space(&uri)).unwrap() {
                    Some(hosted) => match store.space_delete(&hosted, now()) {
                        Ok(()) => Reply::nothing(),
                        Err(e) => refused(&e),
                    },
                    None => none(),
                }
            }
            _ => Reply::error(501, "MethodNotImplemented", "Method Not Implemented"),
        }
    }
}

/// An archive of a space's own half as the reference gives it, and as this server did
/// once: without the field that says who was taken out of the writers.
pub fn without_taken_out(archive: &[u8]) -> Vec<u8> {
    use solarpds_space::star::{Item, LIMITS, Reader, end, head, pair};
    let mut reader = Reader::in_any_order(LIMITS);
    reader.feed(archive);
    let mut out = Vec::new();
    while let Some(item) = reader.next().unwrap() {
        match item {
            Item::Meta(meta) => {
                let meta = Value::decode(meta).unwrap();
                let mut kept = solarpds_drisl::Map::new();
                for field in ["ver", "$type", "space"] {
                    kept.insert(field.into(), meta.get(field).unwrap().clone());
                }
                let mut bytes = Vec::new();
                assert!(Value::Map(kept).encode(&mut bytes));
                head(&bytes, &mut out);
            }
            Item::Pair { key, value } => pair(key, value, &mut out),
            Item::End => end(&mut out),
        }
    }
    out
}

/// Checks a signature on P-256 as whoever is brought a credential does.
fn signed(key: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool {
    use p256::ecdsa::signature::Verifier;
    let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(key).unwrap();
    let signature = p256::ecdsa::Signature::from_slice(signature);
    signature.is_ok_and(|signature| key.verify(message, &signature).is_ok())
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let n = three
            .iter()
            .chain([&0, &0])
            .take(3)
            .fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..=three.len() {
            out.push(char::from(LETTERS[(n >> (18 - 6 * i)) as usize & 63]));
        }
    }
    out
}

// ── What accounts have in spaces ──

/// A record with some text and pictures.
pub fn note(text: &str, pictures: &[&[u8]]) -> Vec<u8> {
    let blobs: Vec<Json> = pictures
        .iter()
        .map(|picture| {
            json!({
                "$type": "blob", "ref": {"$link": Cid::of_raw(picture).to_string()},
                "mimeType": "image/png", "size": picture.len(),
            })
        })
        .collect();
    let json = json!({"$type": NOTE, "text": text, "pictures": blobs}).to_string();
    let mut out = Vec::new();
    let value = solarpds_drisl::from_json(json.as_bytes()).unwrap();
    assert!(value.encode(&mut out));
    out
}

/// Writes a record in a space, with its pictures.
pub fn write(store: &Store, did: &str, uri: &str, key: &str, text: &str, pictures: &[&[u8]]) {
    let who = store.account(did).unwrap().unwrap();
    for picture in pictures {
        store
            .upload_blob(&who, &mut &picture[..], "image/png", now())
            .unwrap();
    }
    let path = format!("{NOTE}/{key}");
    let put = SpaceWrite::Put {
        path: RepoPath::new(&path).unwrap(),
        record: &note(text, pictures),
    };
    store
        .space_write(&who, space(uri), &[put], now())
        .unwrap()
        .unwrap();
}

/// Makes a space whose members and policy are published in it, or are not.
pub fn found(store: &Store, did: &str, uri: &str, members: &[&str], published: bool) {
    let who = store.account(did).unwrap().unwrap();
    let policy = json!({
        "$type": "com.atproto.memberspace.policy",
        "publishPolicy": published, "publishMembers": published,
    });
    let policy = solarpds_drisl::from_json(policy.to_string().as_bytes()).unwrap();
    store
        .space_create(&who, space(uri), &Policy::read(&policy).unwrap(), now())
        .unwrap();
    enrol(store, uri, members);
}

/// Makes these members of a space, who may read and write.
pub fn enrol(store: &Store, uri: &str, members: &[&str]) {
    let hosted = store.hosted_space(space(uri)).unwrap().unwrap();
    let both = Member {
        read: true,
        write: true,
    };
    let members: Vec<(Did<'_>, Member)> = members
        .iter()
        .map(|did| (Did::new(did).unwrap(), both))
        .collect();
    store.space_members_put(&hosted, &members, now()).unwrap();
}

/// Has an account active in a store whatever the store knows of its DID, as only a server
/// that is broken would.
pub fn active_all_the_same(store: &Store, did: &str) {
    let who = store.account(did).unwrap().unwrap();
    let signing = store.signing_key_public(&who).unwrap().unwrap();
    let mut state = plc::State::new(Vec::new(), &signing, "mover.test", "https://new.test");
    if let Some(kem) = store.kem_key(&who).unwrap() {
        let kem = SigningKey::from_bytes(Curve::P256, &kem).unwrap().public();
        state = state.with_method("atproto_kem", &kem);
    }
    let mut doc = Vec::new();
    assert!(plc::document(did, &state).encode(&mut doc));
    let handle = who.handle.as_deref();
    store.activate_as(did, handle, &doc, now()).unwrap();
}

/// Has a deactivated account do something all the same.
pub fn while_active(store: &Store, did: &str, what: impl FnOnce()) {
    active_all_the_same(store, did);
    what();
    store.deactivate(did, now()).unwrap();
}

/// The members of a space that is here, by DID; `None` if it is not here.
pub fn members(store: &Store, uri: &str) -> Option<Vec<String>> {
    let hosted = store.hosted_space(space(uri)).unwrap()?;
    hosted.policy()?;
    let mut members = Vec::new();
    store
        .space_members(&hosted, None, &mut |did, _| {
            members.push(did.to_owned());
            true
        })
        .unwrap();
    members.sort();
    Some(members)
}

/// An account's records in a space, by path; `None` if it has no repo there.
pub fn records(store: &Store, did: &str, uri: &str) -> Option<BTreeMap<String, Vec<u8>>> {
    let who = store.account(did).unwrap()?;
    let head = store.space_head(&who, space(uri)).unwrap()?;
    let mut records = BTreeMap::new();
    store
        .space_records(&head, None, None, true, true, &mut |path, _, bytes| {
            records.insert(path.to_owned(), bytes.to_vec());
            true
        })
        .unwrap();
    Some(records)
}

/// The names of an account's notes in a space.
pub fn notes(store: &Store, did: &str, uri: &str) -> Vec<String> {
    let found = records(store, did, uri).unwrap_or_default();
    found
        .keys()
        .filter_map(|path| path.strip_prefix(&format!("{NOTE}/")).map(str::to_owned))
        .collect()
}

/// Whether an account is active in a store, if it is there.
pub fn active(store: &Store, did: &str) -> Option<bool> {
    let who = store.account(did).unwrap()?;
    Some(store.account_status(&who).unwrap().is_none())
}

/// Makes an account in a store with a DID of its own, by the program.
pub fn make_account(
    dir: &TempDir,
    db: &str,
    handle: &str,
    hostname: &str,
    directory: &Directory,
) -> String {
    let args = [
        "create-account",
        db,
        "--handle",
        handle,
        "--hostname",
        hostname,
        "--plc",
        &directory.url,
    ];
    let said = Ran::of(&solarpds(dir, &args).output().unwrap()).done();
    said.split_whitespace()
        .find(|word| word.starts_with("did:plc:"))
        .unwrap()
        .trim_end_matches(',')
        .to_owned()
}
