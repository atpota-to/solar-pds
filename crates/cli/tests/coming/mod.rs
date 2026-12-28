//! An account that comes in over the network as a tool of others brings it: call by call,
//! against the program as it serves.
//!
//! The old server is not here. What a tool gets there is made by the test with that server's
//! store: the token, the repo, the blobs and the signed operation. So the test can be an old
//! server that lies as well.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::TempDir;
use crate::mover::{Directory, Ran, now, solarpds};
use serde_json::{Value as Json, json};
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Account, RecordWrite, Store};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const CREATE: &str = "com.atproto.server.createAccount";
pub const SIGN_IN: &str = "com.atproto.server.createSession";
pub const SESSION: &str = "com.atproto.server.getSession";
pub const IMPORT: &str = "com.atproto.repo.importRepo";
pub const MISSING: &str = "com.atproto.repo.listMissingBlobs";
pub const UPLOAD: &str = "com.atproto.repo.uploadBlob";
pub const STATUS: &str = "com.atproto.server.checkAccountStatus";
pub const WANTED: &str = "com.atproto.identity.getRecommendedDidCredentials";
pub const SUBMIT: &str = "com.atproto.identity.submitPlcOperation";
pub const ACTIVATE: &str = "com.atproto.server.activateAccount";
pub const PREFERENCES: &str = "app.bsky.actor.getPreferences";
pub const PUT_PREFERENCES: &str = "app.bsky.actor.putPreferences";

pub const JSON: &str = "application/json";
pub const CAR: &str = "application/vnd.ipld.car";
pub const POST: &str = "app.bsky.feed.post";

/// The name that the account has in its DID.
pub const HANDLE: &str = "ann.example.org";
/// The server that it comes to.
pub const HERE: &str = "new.test";

/// A key of somebody's own.
pub fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[n; 32]).unwrap()
}

pub fn did_key(n: u8) -> String {
    key(n).public().to_did_key()
}

/// A value of a DID's operations as a tool sends it.
pub fn as_json(value: &Value) -> Json {
    let (mut bytes, mut text) = (Vec::new(), Vec::new());
    assert!(value.encode(&mut bytes));
    solarpds_drisl::to_json(&bytes, &mut text).unwrap();
    serde_json::from_slice(&text).unwrap()
}

pub fn as_value(json: &Json) -> Value {
    solarpds_drisl::from_json(json.to_string().as_bytes()).unwrap()
}

/// What a server answered.
#[derive(Debug, Clone)]
pub struct Answer {
    pub status: u16,
    pub head: String,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> Json {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| panic!("no JSON: {self:?}"))
    }

    /// It did what was asked.
    #[track_caller]
    pub fn done(self) -> Answer {
        assert_eq!(self.status, 200, "{}", self.text());
        self
    }

    /// It said no, by this name and with these words.
    #[track_caller]
    pub fn refused(self, status: u16, name: &str, words: &str) -> Answer {
        let text = self.text();
        assert_eq!(
            (self.status, &self.json()["error"]),
            (status, &json!(name)),
            "{text}"
        );
        assert!(text.contains(words), "no {words:?} in {text}");
        self
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (it, value) = line.split_once(':')?;
            it.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

/// The program while it serves. It is stopped as by a power cut when this goes.
pub struct Serving {
    child: Child,
    pub address: SocketAddr,
    log: Arc<Mutex<String>>,
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Serving {
    /// What it has written to its log.
    pub fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// Waits until its log has this. What it said before an answer can be read here only
    /// after that answer, since another thread takes the lines in.
    #[track_caller]
    pub fn says(&self, words: &str) {
        let end = Instant::now() + Duration::from_secs(60);
        while !self.log().contains(words) {
            assert!(Instant::now() < end, "no {words:?} in:\n{}", self.log());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether it is still there.
    pub fn is_up(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    pub fn process(&self) -> u32 {
        self.child.id()
    }

    /// Sends a request and gives the connection, on which the answer comes.
    pub fn send(
        &self,
        (method, target): (&str, &str),
        token: Option<&str>,
        body: Option<(&str, &[u8])>,
    ) -> TcpStream {
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(120)))
            .unwrap();
        let mut head = format!("{method} /xrpc/{target} HTTP/1.1\r\nHost: {HERE}\r\n");
        if let Some(token) = token {
            head.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        let (kind, body) = body.unwrap_or_default();
        if !kind.is_empty() {
            head.push_str(&format!("Content-Type: {kind}\r\n"));
        }
        if method == "POST" {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("Connection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        // It may have answered before it has read all of it.
        let _ = stream.write_all(body);
        stream
    }

    pub fn ask(
        &self,
        what: (&str, &str),
        token: Option<&str>,
        body: Option<(&str, &[u8])>,
    ) -> Answer {
        answer(self.send(what, token, body))
    }

    pub fn get(&self, target: &str, token: &str) -> Answer {
        let token = Some(token).filter(|it| !it.is_empty());
        self.ask(("GET", target), token, None)
    }

    pub fn post(&self, nsid: &str, token: &str, body: &Json) -> Answer {
        let token = Some(token).filter(|it| !it.is_empty());
        let body = body.to_string();
        self.ask(("POST", nsid), token, Some((JSON, body.as_bytes())))
    }

    /// The same with no body at all.
    pub fn post_nothing(&self, nsid: &str, token: &str) -> Answer {
        self.ask(("POST", nsid), Some(token), None)
    }
}

/// Reads an answer to its end.
pub fn answer(mut stream: TcpStream) -> Answer {
    let mut all = Vec::new();
    let read = stream.read_to_end(&mut all);
    let end = all.windows(4).position(|w| w == b"\r\n\r\n");
    let end = end.unwrap_or_else(|| panic!("no answer: {read:?}"));
    let head = String::from_utf8(all[..end].to_vec()).unwrap();
    Answer {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        head,
        body: all[end + 4..].to_vec(),
    }
}

/// An account at an old server, the directory, and the store that it comes to.
pub struct Scene {
    pub dir: TempDir,
    pub directory: Directory,
    pub did: String,
    /// The blob that a post of its shows.
    pub picture: Vec<u8>,
}

/// A record of this kind with these fields.
pub fn record(kind: &str, fields: Json) -> Vec<u8> {
    let mut fields = fields;
    fields["$type"] = json!(kind);
    let mut bytes = Vec::new();
    assert!(as_value(&fields).encode(&mut bytes));
    bytes
}

impl Scene {
    /// The account has the rotation key 1 above its server's, two posts and a picture.
    pub fn new(name: &str) -> Scene {
        let dir = TempDir::new(&format!("coming-{name}"));
        let directory = Directory::start();
        let mut scene = Scene {
            dir,
            directory,
            did: String::new(),
            picture: format!("a picture of {name}").into_bytes(),
        };
        scene.did = scene.account("old.db", HANDLE, "old.test", &[did_key(1)]);
        let old = scene.old();
        let account = scene.at(&old);
        old.upload_blob(&account, &mut &scene.picture[..], "image/png", now())
            .unwrap();
        scene.write("one", &json!({"text": "one"}));
        scene.write(
            "two",
            &json!({"text": "two", "picture": scene.picture_ref()}),
        );
        drop(Store::open(&scene.dir.file("new.db")).unwrap());
        scene
    }

    /// How a record names the picture.
    pub fn picture_ref(&self) -> Json {
        blob_ref(&self.picture, "image/png")
    }

    /// Makes an account in a store.
    pub fn account(&self, db: &str, handle: &str, host: &str, keys: &[String]) -> String {
        let mut args = vec!["create-account", db, "--handle", handle, "--hostname", host];
        for key in keys {
            args.extend(["--recovery-key", key]);
        }
        let said = self.run(&args, &["--any-handle"]).done();
        let did = said
            .split_whitespace()
            .find(|it| it.starts_with("did:plc:"));
        did.unwrap().trim_end_matches(',').to_owned()
    }

    pub fn run(&self, args: &[&str], more: &[&str]) -> Ran {
        let mut all = args.to_vec();
        all.extend(more);
        all.extend(["--plc", &self.directory.url]);
        Ran::of(&solarpds(&self.dir, &all).output().unwrap())
    }

    /// The store of the old server.
    pub fn old(&self) -> Store {
        Store::open_existing(&self.dir.file("old.db")).unwrap()
    }

    /// The store of the new one.
    pub fn new_store(&self) -> Store {
        Store::open_existing(&self.dir.file("new.db")).unwrap()
    }

    /// The account in a store.
    pub fn at(&self, store: &Store) -> Account {
        store.account(&self.did).unwrap().unwrap()
    }

    /// Whether it is active at the new server, if it is there.
    pub fn is_active(&self) -> Option<bool> {
        crate::mover::active(&self.new_store(), &self.did)
    }

    /// Writes a post at the old server.
    pub fn write(&self, rkey: &str, fields: &Json) {
        let record = record(POST, fields.clone());
        let write = RecordWrite::Create {
            collection: POST,
            rkey,
            record: &record,
        };
        self.old().write(&self.did, &[write], now()).unwrap();
    }

    /// The repo as the old server gives it.
    pub fn repo(&self) -> Vec<u8> {
        let old = self.old();
        car(&old, &self.at(&old))
    }

    /// Opens the door in, or changes it, and gives what was said.
    pub fn let_in(&self, more: &[&str]) -> String {
        let args = ["let-in", "new.db", &self.did, "--hostname", HERE];
        self.run(&args, more).done()
    }

    /// The pass of a door that is opened now.
    pub fn pass(&self, more: &[&str]) -> String {
        let said = self.let_in(more);
        let words = "Its pass, which is shown this once: ";
        let rest = said.split_once(words).unwrap_or_else(|| panic!("{said}")).1;
        rest.split_whitespace().next().unwrap().to_owned()
    }

    /// Has the new server run.
    pub fn serve(&self) -> Serving {
        let args = [
            "serve",
            "new.db",
            "--hostname",
            HERE,
            "--listen",
            "127.0.0.1:0",
            "--plc",
            &self.directory.url,
        ];
        let mut child = solarpds(&self.dir, &args)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let log = Arc::new(Mutex::new(String::new()));
        let (kept, errors) = (log.clone(), child.stderr.take().unwrap());
        std::thread::spawn(move || {
            for line in BufReader::new(errors).lines().map_while(Result::ok) {
                let mut kept = kept.lock().unwrap();
                kept.push_str(&line);
                kept.push('\n');
            }
        });
        let address = line.trim().strip_prefix("listening on ");
        let address = address.unwrap_or_else(|| panic!("{line}: {}", log.lock().unwrap()));
        Serving {
            address: address.parse().unwrap(),
            child,
            log,
        }
    }

    /// What the old server signs for the tool to bring the account with.
    pub fn token(&self) -> String {
        self.token_that(json!({}))
    }

    /// The same with other words in it.
    pub fn token_that(&self, change: Json) -> String {
        let now = now() / 1_000_000;
        let mut claims = json!({
            "iat": now, "iss": self.did, "aud": format!("did:web:{HERE}"), "exp": now + 60,
            "lxm": CREATE, "jti": "0123456789abcdef",
        });
        for (name, value) in change.as_object().unwrap() {
            claims[name] = value.clone();
        }
        let old = self.old();
        let claims = claims.to_string();
        let token = old.sign_service_token(&self.at(&old), claims.as_bytes());
        token.unwrap().unwrap()
    }

    /// What a tool sends to have the account made.
    pub fn wish(&self, pass: &str) -> Json {
        json!({
            "did": self.did, "handle": HANDLE, "password": pass, "email": "ann@example.org",
            "inviteCode": "",
        })
    }

    pub fn create(&self, server: &Serving, pass: &str) -> Answer {
        server.post(CREATE, &self.token(), &self.wish(pass))
    }

    /// A session at the new server, by the pass.
    pub fn sign_in(&self, server: &Serving, pass: &str) -> String {
        let body = json!({"identifier": self.did, "password": pass});
        access(&server.post(SIGN_IN, "", &body).done())
    }

    pub fn import(&self, server: &Serving, session: &str) -> Answer {
        server.ask(("POST", IMPORT), Some(session), Some((CAR, &self.repo())))
    }

    /// Brings every blob that is missing, and gives how many there were.
    pub fn bring_blobs(&self, server: &Serving, session: &str) -> usize {
        let old = self.old();
        let account = self.at(&old);
        let (mut cursor, mut brought) = (String::new(), 0);
        loop {
            let page = server.get(&format!("{MISSING}?limit=500{cursor}"), session);
            let page = page.done().json();
            let blobs = page["blobs"].as_array().unwrap();
            for blob in blobs {
                let cid = Cid::parse(blob["cid"].as_str().unwrap()).unwrap();
                let blob = old.blob(&account, &cid).unwrap().unwrap();
                let bytes = std::fs::read(blob.path).unwrap();
                let sent = Some(("*/*", &bytes[..]));
                server.ask(("POST", UPLOAD), Some(session), sent).done();
                brought += 1;
            }
            match page["cursor"].as_str() {
                Some(next) if !blobs.is_empty() => cursor = format!("&cursor={next}"),
                _ => return brought,
            }
        }
    }

    /// An operation that the old server signs, which changes these fields of what the DID is
    /// now, as the reference makes one.
    pub fn signed(&self, wanted: &Json) -> Json {
        self.signed_by(&self.old().plc_rotation_key().unwrap(), wanted)
    }

    pub fn signed_by(&self, by: &SigningKey, wanted: &Json) -> Json {
        let log = self.directory.log(&self.did);
        let last = log.last().unwrap();
        let mut fields = as_json(last);
        for name in [
            "rotationKeys",
            "alsoKnownAs",
            "verificationMethods",
            "services",
        ] {
            if let Some(value) = wanted.get(name) {
                fields[name] = value.clone();
            }
        }
        let state = plc::state_of(&as_value(&fields)).unwrap();
        let op = state.operation(Some(&plc::cid(last).unwrap()));
        as_json(&plc::sign(&op, by).unwrap())
    }

    pub fn submit(&self, server: &Serving, session: &str, op: &Json) -> Answer {
        server.post(SUBMIT, session, &json!({"operation": op}))
    }

    /// What the DID is now.
    pub fn state(&self) -> State {
        self.directory.state(&self.did)
    }

    /// Goes the whole way as a tool does, from its beginning, and gives the session.
    pub fn goes_in(&self, server: &Serving, pass: &str) -> String {
        self.create(server, pass).done();
        let session = self.sign_in(server, pass);
        self.import(server, &session).done();
        self.bring_blobs(server, &session);
        let wanted = server.get(WANTED, &session).done().json();
        let op = self.signed(&wanted);
        self.submit(server, &session, &op).done();
        server.post_nothing(ACTIVATE, &session).done();
        session
    }

    /// The account is active here with all that it had, and its DID says so.
    #[track_caller]
    pub fn is_here(&self, server: &Serving) {
        assert_eq!(self.is_active(), Some(true));
        let store = self.new_store();
        let state = self.state();
        assert_eq!(state.pds(), Some("https://new.test"));
        let account = self.at(&store);
        let key = store.signing_key_public(&account).unwrap().unwrap();
        assert_eq!(state.signing_key(), Some(&*key.to_did_key()));
        assert!(store.missing_blobs(&account).unwrap().is_empty());
        assert!(store.before(&self.did).unwrap().operation.is_none());
        assert!(store.spaces_on(&account).unwrap());
        let post = format!(
            "com.atproto.repo.getRecord?repo={}&collection={POST}&rkey=two",
            self.did
        );
        assert_eq!(server.get(&post, "").done().json()["value"]["text"], "two");
        let cid = Cid::of_raw(&self.picture);
        let blob = format!("com.atproto.sync.getBlob?did={}&cid={cid}", self.did);
        let blob = server.get(&blob, "").done();
        assert_eq!(blob.body, self.picture);
        assert_eq!(blob.header("content-type"), Some("image/png"));
    }
}

pub fn blob_ref(bytes: &[u8], kind: &str) -> Json {
    json!({
        "$type": "blob", "ref": {"$link": Cid::of_raw(bytes).to_string()},
        "mimeType": kind, "size": bytes.len(),
    })
}

/// A repo of an account in a store.
pub fn car(store: &Store, account: &Account) -> Vec<u8> {
    let mut car = Vec::new();
    let mut export = store.export_start(account, None);
    while store.export_next(&mut export, &mut car, 1 << 20).unwrap() {}
    car
}

/// The token to ask with, from the answer that gives a session.
pub fn access(answer: &Answer) -> String {
    answer.json()["accessJwt"].as_str().unwrap().to_owned()
}
