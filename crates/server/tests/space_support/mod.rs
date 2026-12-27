//! What the tests of spaces share: servers that reach each other over real
//! connections, the accounts that live on them, and a stand-in for the rest
//! of the internet, which keeps what it was asked and can be made to fail.
//!
//! Every server has a name under `.test`, which its accounts' DID documents
//! give with `https`, as they would a real one. Only the stand-in knows
//! where such a name is. What someone who keeps a copy of a space does is in
//! [`syncer`], and what brings an account from another server in [`mover`].
//! A server in a process of its own, whose memory can be measured, is in
//! [`apart`].
//!
//! What a test needs to be there already, a record in a space or a space
//! itself, goes straight into the store: see [`Server::write`] and
//! [`Server::keep_space`].

// Each test file is a program of its own, and none uses all of this.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

pub mod apart;
pub mod mover;
#[path = "../oauth_support/mod.rs"]
pub mod oauth;
pub mod syncer;

use oauth::{Client, Reply, TempDir, now, read_reply};
use serde_json::{Value, json};
use solarpds_drisl::sha256;
use solarpds_oauth::tokens::{Kept, SessionId};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Ask, Config, Limits, Outside, Told, Trouble, Wanted, serve};
use solarpds_space::Policy;
use solarpds_store::space::SpaceWrite;
use solarpds_store::{Account, Approved, NewSession, Store};
use solarpds_syntax::{RepoPath, SpaceRef};
/// How long anything is waited for before it counts as never coming.
pub use solarpds_testkit::run::patience;
use std::collections::HashMap;
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The time in microseconds, as a server has it that is written to. With whole seconds two
/// people who write one after the other may have the same revision, and then the later word
/// is not known for the later.
fn now_micros() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}

/// Waits until something is so.
pub fn until(what: &str, so: impl Fn() -> bool) {
    let began = Instant::now();
    while !so() {
        assert!(began.elapsed() < patience(), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// How a server was asked something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// For what is there, to sign someone in.
    Get,
    /// For what is there, for a space.
    GetForSpace,
    /// With a head and a body.
    Ask,
    /// For the TXT records of a name.
    Texts,
}

/// One thing one of the servers asked.
#[derive(Debug, Clone)]
pub struct Asked {
    /// The name of the server that asked.
    pub by: String,
    /// How.
    pub how: How,
    /// `GET` or `POST`, or nothing for a name.
    pub method: &'static str,
    /// Where, or the name.
    pub at: String,
    /// The `Authorization` header.
    pub authorization: Option<String>,
    /// The headers that came with it, but for those every request has.
    pub headers: Vec<(String, String)>,
    /// The body, or null if there was none.
    pub json: Value,
}

/// What is the matter with a server.
#[derive(Debug, Clone, Copy)]
pub enum Ill {
    /// It cannot be reached.
    Down,
    /// It takes this long over everything.
    Slow(Duration),
    /// It answers everything with this status, and with this many seconds
    /// in `Retry-After`.
    Says(u16, Option<u64>),
}

/// Says that it is over when it is let go of, also by a test that fails: who
/// goes on until then would go on for ever.
pub struct Over<'a>(pub &'a AtomicBool);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// What works out an answer from what it was asked.
pub type Living = Arc<dyn Fn(&Asked) -> Told + Send + Sync>;

/// The rest of the internet, as every server of a test sees it.
#[derive(Default)]
pub struct World {
    /// What is said at an address, by its URL with or without what follows
    /// a `?`. Or the TXT records of a name, with a line for each.
    there: Mutex<HashMap<String, Told>>,
    /// Who works out what is said at an address, by its URL without what
    /// follows a `?`.
    pub living: Mutex<HashMap<String, Living>>,
    /// Where the servers are that are real, by name.
    servers: Mutex<HashMap<String, SocketAddr>>,
    /// Who is ill, by name.
    ill: Mutex<HashMap<String, Ill>>,
    /// Everything asked, in order.
    pub asked: Mutex<Vec<Asked>>,
}

impl World {
    /// A world with nothing in it.
    pub fn new() -> Arc<World> {
        Arc::default()
    }

    /// Puts something at an address, or records at a name.
    pub fn put(&self, at: &str, body: impl Into<Vec<u8>>) {
        self.say(at, 200, None, body);
    }

    /// Says what is answered at an address, whatever is asked there.
    pub fn say(&self, at: &str, status: u16, retry_after: Option<u64>, body: impl Into<Vec<u8>>) {
        let told = Told {
            status,
            retry_after,
            body: body.into(),
        };
        self.there.lock().unwrap().insert(at.into(), told);
    }

    /// Has the answer at an address worked out from what is asked there. It
    /// may take its time, and do something meanwhile.
    pub fn does(&self, at: &str, works_out: impl Fn(&Asked) -> Told + Send + Sync + 'static) {
        self.living
            .lock()
            .unwrap()
            .insert(at.into(), Arc::new(works_out));
    }

    /// Makes a server ill.
    pub fn make(&self, host: &str, ill: Ill) {
        self.ill.lock().unwrap().insert(host.into(), ill);
    }

    /// Makes it well again.
    pub fn heal(&self, host: &str) {
        self.ill.lock().unwrap().remove(host);
    }

    /// Everything asked since this was last called.
    pub fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    /// How often something was asked at an address that begins like this,
    /// since [`World::asked`] was last called.
    pub fn count_asked(&self, at: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .filter(|asked| asked.at.starts_with(at))
            .count()
    }

    /// Waits until something is asked at an address that begins like this,
    /// and gives the first that was. It is not asked any more after that.
    pub fn first_asked(&self, at: &str) -> Asked {
        let find = || {
            let asked = self.asked.lock().unwrap();
            asked.iter().position(|asked| asked.at.starts_with(at))
        };
        until(&format!("nobody asks at {at}"), || find().is_some());
        let first = find().unwrap();
        self.asked.lock().unwrap().remove(first)
    }

    /// The answer to one question.
    fn answer(&self, ask: Asked, body: &[u8], until: Instant) -> Result<Told, Trouble> {
        let (by, at) = (ask.by.clone(), ask.at.clone());
        let (method, authorization) = (ask.method, ask.authorization.clone());
        self.asked.lock().unwrap().push(ask.clone());
        let unreachable = |why: &str| Trouble::Unreachable(format!("{at}: {why}"));
        let rest = at.strip_prefix("https://");
        let host = rest.map_or(at.as_str(), |rest| rest.split('/').next().unwrap());
        let ill = self.ill.lock().unwrap().get(host).copied();
        match ill {
            Some(Ill::Down) => return Err(unreachable("it is down")),
            Some(Ill::Says(status, retry_after)) => {
                return Ok(Told {
                    status,
                    retry_after,
                    body: Vec::new(),
                });
            }
            Some(Ill::Slow(for_long)) => {
                let left = until.saturating_duration_since(Instant::now());
                std::thread::sleep(for_long.min(left));
            }
            None => {}
        }
        if Instant::now() >= until {
            return Err(unreachable("out of time"));
        }
        let bare = at.split('?').next().unwrap();
        let living = self.living.lock().unwrap().get(bare).cloned();
        if let Some(works_out) = living {
            return Ok(works_out(&ask));
        }
        let there = self.there.lock().unwrap();
        let found = there.get(&at).or_else(|| there.get(bare));
        if let Some(told) = found {
            return Ok(told.clone());
        }
        drop(there);
        let servers = self.servers.lock().unwrap();
        let (Some(rest), Some(address)) = (rest, servers.get(host).copied()) else {
            return Err(unreachable("there is nothing"));
        };
        // Every server is a network of its own, as it would be anywhere but
        // on one machine.
        let mut names: Vec<_> = servers.keys().collect();
        names.sort();
        let network = names.iter().position(|name| **name == by).unwrap_or(99);
        drop(servers);
        let mut headers = format!("X-Forwarded-For: 198.18.{network}.1\r\n");
        for (name, value) in &ask.headers {
            headers += &format!("{name}: {value}\r\n");
        }
        if let Some(authorization) = authorization {
            headers += &format!("Authorization: {authorization}\r\n");
        }
        if !body.is_empty() {
            headers += "Content-Type: application/json\r\n";
        }
        let path = &rest[host.len()..];
        let body = std::str::from_utf8(body).unwrap();
        let reply = send(address, host, method, path, &headers, body);
        Ok(Told {
            status: reply.status,
            retry_after: reply.header("retry-after").and_then(|s| s.parse().ok()),
            body: reply.body,
        })
    }
}

/// Sends one request on a connection of its own and reads the answer.
/// `headers` are whole lines.
pub fn send(
    address: SocketAddr,
    host: &str,
    method: &str,
    path: &str,
    headers: &str,
    body: &str,
) -> Reply {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(patience())).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    read_reply(&mut stream, method == "HEAD")
}

/// The way to everyone else from the server called `by`.
pub fn way(world: &Arc<World>, by: &str) -> impl Outside + 'static {
    Way {
        world: world.clone(),
        by: by.into(),
    }
}

/// The way from one server to [`World`].
struct Way {
    /// The world.
    world: Arc<World>,
    /// The name of the server whose way it is.
    by: String,
}

impl Way {
    /// Asks for what is at `at`.
    fn get(&self, how: How, at: &str, until: Instant) -> Result<Told, Trouble> {
        let asked = Asked {
            by: self.by.clone(),
            how,
            method: "GET",
            at: at.into(),
            authorization: None,
            headers: Vec::new(),
            json: Value::Null,
        };
        self.world.answer(asked, b"", until)
    }
}

/// What is made of an answer by whoever only wants what is there.
fn body(told: Told, wanted: Wanted) -> Result<Vec<u8>, Trouble> {
    match told.status {
        200 if told.body.len() > wanted.most() => Err(Trouble::Unfit("it is too large")),
        200 => Ok(told.body),
        status => Err(Trouble::Status(status)),
    }
}

impl Outside for Way {
    fn get(&self, url: &str, wanted: Wanted, until: Instant) -> Result<Vec<u8>, Trouble> {
        body(self.get(How::Get, url, until)?, wanted)
    }

    fn get_for_spaces(
        &self,
        url: &str,
        wanted: Wanted,
        until: Instant,
    ) -> Result<Vec<u8>, Trouble> {
        body(self.get(How::GetForSpace, url, until)?, wanted)
    }

    fn texts(&self, name: &str, until: Instant) -> Result<Vec<String>, Trouble> {
        let told = self.get(How::Texts, name, until)?;
        let all = String::from_utf8(told.body).unwrap();
        Ok(all.lines().map(str::to_owned).collect())
    }

    fn ask(&self, ask: &Ask<'_>, until: Instant) -> Result<Told, Trouble> {
        let asked = Asked {
            by: self.by.clone(),
            how: How::Ask,
            method: ask.method,
            at: ask.url.into(),
            authorization: ask.authorization.map(str::to_owned),
            headers: ask
                .headers
                .iter()
                .map(|(name, value)| ((*name).into(), (*value).into()))
                .collect(),
            json: serde_json::from_slice(ask.json).unwrap_or(Value::Null),
        };
        self.world.answer(asked, ask.json, until)
    }
}

/// Someone with an account.
pub struct Person {
    /// Their DID.
    pub did: String,
    /// Their handle.
    pub handle: String,
    /// The name of the server they live on.
    pub host: String,
    /// The key their repo is signed with.
    pub key: SigningKey,
    /// The key that MACs are agreed on with.
    pub kem: SigningKey,
}

impl Person {
    /// Someone called `name`, who lives on this server. The name makes the
    /// DID and the keys, which are the same every time.
    pub fn new(name: &str, host: &str) -> Person {
        let seed = sha256(name.as_bytes());
        let letters = b"abcdefghijklmnopqrstuvwxyz234567";
        let id: String = seed[..24]
            .iter()
            .map(|byte| char::from(letters[usize::from(byte % 32)]))
            .collect();
        Person {
            did: format!("did:plc:{id}"),
            handle: format!("{name}.{host}"),
            host: host.into(),
            key: SigningKey::from_bytes(Curve::K256, &sha256(&seed)).unwrap(),
            kem: SigningKey::from_bytes(Curve::P256, &sha256(&sha256(&seed))).unwrap(),
        }
    }

    /// Their DID document.
    pub fn document(&self) -> Value {
        let did = &self.did;
        let method = |id: &str, key: &SigningKey| {
            json!({
                "id": format!("{did}#{id}"),
                "type": "Multikey",
                "controller": did,
                "publicKeyMultibase": key.public().to_multikey(),
            })
        };
        json!({
            "@context": ["https://www.w3.org/ns/did/v1", "https://w3id.org/security/multikey/v1"],
            "id": did,
            "alsoKnownAs": [format!("at://{}", self.handle)],
            "verificationMethod": [
                method("atproto", &self.key),
                method("atproto_kem", &self.kem),
            ],
            "service": [{
                "id": "#atproto_pds",
                "type": "AtprotoPersonalDataServer",
                "serviceEndpoint": format!("https://{}", self.host),
            }],
        })
    }

    /// Where their DID document is.
    pub fn at(&self) -> String {
        format!("https://plc.directory/{}", self.did)
    }

    /// Puts their DID document where everyone looks for it.
    pub fn publish(&self, world: &World) {
        world.put(&self.at(), self.document().to_string());
    }

    /// The same person with another signing key, made from `seed`, as after
    /// they changed it. Nobody knows of it until it is published.
    pub fn with_key(&self, curve: Curve, seed: u8) -> Person {
        Person {
            did: self.did.clone(),
            handle: self.handle.clone(),
            host: self.host.clone(),
            key: SigningKey::from_bytes(curve, &sha256(&[seed])).unwrap(),
            kem: SigningKey::from_bytes(Curve::P256, &self.kem.to_bytes()).unwrap(),
        }
    }

    /// A space of theirs, by its last part.
    pub fn space(&self, skey: &str) -> String {
        format!("at:space/{}/com.example.room/{skey}", self.did)
    }

    /// The `Authorization` line of a service token of theirs for one method
    /// of the server of `aud`, as their own server would make it. `more` is
    /// put over the claims it would have, and null takes one out.
    pub fn service_token(&self, aud: &str, lxm: &str, more: Value) -> String {
        let now = now();
        let mut claims = json!({
            "iss": self.did,
            "aud": aud,
            "lxm": lxm,
            "iat": now,
            "exp": now + 60,
            "jti": oauth::unique(),
        });
        put_over(&mut claims, more);
        let header = json!({"typ": "JWT", "alg": alg(&self.key)});
        let token = oauth::sign(&self.key, &header, &claims);
        format!("Authorization: Bearer {token}\r\n")
    }
}

/// The policy of a space with a list of members, and whether those who are
/// not on it may read or write there too. Nothing of it is published.
pub fn by_members(public_read: bool, public_write: bool) -> Value {
    json!({
        "$type": "com.atproto.memberspace.policy",
        "publicRead": public_read,
        "publicWrite": public_write,
        "publishPolicy": false,
        "publishMembers": false,
    })
}

/// Puts `more` over what an object has. Null takes something out.
pub fn put_over(object: &mut Value, more: Value) {
    let object = object.as_object_mut().unwrap();
    for (name, value) in more.as_object().into_iter().flatten() {
        if value.is_null() {
            object.remove(name);
        } else {
            object.insert(name.clone(), value.clone());
        }
    }
}

/// The name that a token has for the algorithm of a key.
pub fn alg(key: &SigningKey) -> &'static str {
    match key.curve() {
        Curve::K256 => "ES256K",
        Curve::P256 => "ES256",
    }
}

/// The order of each curve, by which the two signatures of one message differ.
const ORDERS: [(Curve, &str); 2] = [
    (
        Curve::K256,
        "fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141",
    ),
    (
        Curve::P256,
        "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551",
    ),
];

/// The other of the two signatures there are for each message: the one with
/// the high S, if this has the low one as all made here do.
pub fn other_signature(curve: Curve, signature: &[u8; 64]) -> [u8; 64] {
    let (_, order) = ORDERS.iter().find(|(c, _)| *c == curve).unwrap();
    let mut other = *signature;
    let mut borrow = 0;
    for at in (0..32).rev() {
        let digit = u8::from_str_radix(&order[2 * at..2 * at + 2], 16).unwrap();
        let left = i32::from(digit) - i32::from(signature[32 + at]) - borrow;
        borrow = i32::from(left < 0);
        other[32 + at] = left.rem_euclid(256) as u8;
    }
    assert_eq!(borrow, 0, "S is larger than the order");
    other
}

/// A token, or a header line that ends with one, with the other signature.
pub fn with_other_signature(curve: Curve, token: &str) -> String {
    let (signed, signature) = token.trim_end().rsplit_once('.').unwrap();
    let signature = solarpds_repo::token::from_base64url(signature).unwrap();
    let other = other_signature(curve, &signature.try_into().unwrap());
    let end = &token[token.trim_end().len()..];
    format!("{signed}.{}{end}", solarpds_repo::token::base64url(&other))
}

/// A server that is running.
pub struct Server {
    /// Its name.
    pub host: String,
    /// Where to connect.
    pub address: SocketAddr,
    /// Its store, which can be opened a second time.
    pub path: PathBuf,
    /// The rest of the internet.
    pub world: Arc<World>,
    /// The folder it is in.
    _dir: TempDir,
}

/// Starts a server that other servers of this world can reach by its name.
/// These people live on it, and their documents are published.
pub fn start(world: &Arc<World>, host: &str, people: &[&Person]) -> Server {
    start_with(world, host, people, Limits::default(), &[])
}

/// The same, with these limits and these services in place of real ones.
pub fn start_with(
    world: &Arc<World>,
    host: &str,
    people: &[&Person],
    limits: Limits,
    services: &[(&str, String)],
) -> Server {
    start_seen(world, host, people, limits, services, &|_| {})
}

/// The same, and shows what is about to be served, for whoever can look into
/// it.
pub fn start_seen(
    world: &Arc<World>,
    host: &str,
    people: &[&Person],
    limits: Limits,
    services: &[(&str, String)],
    see: &dyn Fn(&App),
) -> Server {
    let dir = TempDir::new(&format!("{host}-{}", oauth::unique()));
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    for person in people {
        assert_eq!(person.host, host, "they live elsewhere");
        add(&store, person);
        person.publish(world);
    }
    let address = run(store, world, host, limits, services, see);
    Server {
        host: host.into(),
        address,
        path,
        world: world.clone(),
        _dir: dir,
    }
}

/// Adds someone's account to a store, with both of their keys and with the
/// document that names them, so that their spaces are on.
pub fn add(store: &Store, person: &Person) {
    let made = (now() - 3600) * 1_000_000;
    let did = person.did.as_str();
    store.create_account(did, &person.key, made).unwrap();
    let account = store.account(did).unwrap().unwrap();
    store.set_kem_key(&account, &person.kem.to_bytes()).unwrap();
    let document = person.document().to_string();
    let document = solarpds_drisl::from_json(document.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    assert!(document.encode(&mut bytes));
    store
        .set_identity(did, Some(&person.handle), &bytes, made)
        .unwrap();
    assert!(store.spaces_on(&account).unwrap());
}

/// Serves a store under this name, and says where.
fn run(
    store: Store,
    world: &Arc<World>,
    host: &str,
    limits: Limits,
    services: &[(&str, String)],
    see: &dyn Fn(&App),
) -> SocketAddr {
    let hostname = host.into();
    let mut app = App::new(store, Config { hostname }).unwrap();
    for (target, url) in services {
        app.set_service(target, url).unwrap();
    }
    assert!(app.set_outside(Box::new(way(world, host))));
    see(&app);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    world.servers.lock().unwrap().insert(host.into(), address);
    std::thread::spawn(move || panic!("the listener stopped: {}", serve(listener, app, limits)));
    address
}

impl Server {
    /// Another server over the same store, as after a restart. The first is
    /// still there, and is not to be used again.
    pub fn restart(&mut self) {
        self.restart_seen(&|_| {});
    }

    /// The same, and shows what is about to be served.
    pub fn restart_seen(&mut self, see: &dyn Fn(&App)) {
        let store = Store::open(&self.path).unwrap();
        let limits = Limits::default();
        self.address = run(store, &self.world, &self.host, limits, &[], see);
    }

    /// The store, opened a second time.
    pub fn store(&self) -> Store {
        Store::open(&self.path).unwrap()
    }

    /// Someone's account, as it stands.
    pub fn account(&self, person: &Person) -> Account {
        self.store().account(&person.did).unwrap().unwrap()
    }

    /// Writes a record to someone's repo in a space, straight into the store,
    /// and gives the repo's revision. The first makes the repo.
    pub fn write(&self, person: &Person, space: &str, path: &str, record: &Value) -> String {
        let record = solarpds_drisl::from_json(record.to_string().as_bytes()).unwrap();
        let mut bytes = Vec::new();
        assert!(record.encode(&mut bytes));
        let write = SpaceWrite::Put {
            path: RepoPath::new(path).unwrap(),
            record: &bytes,
        };
        let space = SpaceRef::new(space).unwrap();
        let account = self.account(person);
        let made = self
            .store()
            .space_write(&account, space, &[write], now_micros())
            .unwrap();
        made.unwrap().rev.to_string()
    }

    /// Makes someone here the host of a space of theirs under a policy, with
    /// these members, who may read and may write. Nobody writes in it yet. It
    /// goes straight into the tables.
    pub fn keep_space(
        &self,
        person: &Person,
        space: &str,
        policy: &Value,
        members: &[(&Person, bool, bool)],
    ) {
        let account = self.account(person);
        let db = rusqlite::Connection::open(&self.path).unwrap();
        db.busy_timeout(patience()).unwrap();
        self.have_tables(&db, person);
        db.execute(
            "INSERT INTO space (uri, host, policy) VALUES (?1, ?2, ?3)
             ON CONFLICT (uri) DO UPDATE SET host = excluded.host, policy = excluded.policy",
            (space, account.id, policy.to_string()),
        )
        .unwrap();
        for (member, read, write) in members {
            db.execute(
                "INSERT INTO space_member (space, did, read, write)
                 VALUES ((SELECT id FROM space WHERE uri = ?1), ?2, ?3, ?4)",
                (space, &member.did, read, write),
            )
            .unwrap();
        }
    }

    /// Has the store make its tables for spaces, which it does with the first
    /// space, and leaves nothing of that one. Nobody has to be told of it.
    fn have_tables(&self, db: &rusqlite::Connection, person: &Person) {
        let tables = || -> Vec<String> {
            let mut all = db
                .prepare(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name GLOB 'space*'",
                )
                .unwrap();
            let names = all.query_map([], |row| row.get(0)).unwrap();
            names.map(Result::unwrap).collect()
        };
        if !tables().is_empty() {
            return;
        }
        let none = person.space("none");
        let space = SpaceRef::new(&none).unwrap();
        let account = self.account(person);
        self.store()
            .space_create(&account, space, &Policy::Personal, now() * 1_000_000)
            .unwrap();
        for table in tables() {
            db.execute(&format!("DELETE FROM {table}"), []).unwrap();
        }
    }

    /// Deactivates someone's account, as when they have moved away.
    pub fn deactivate(&self, person: &Person) {
        let now = now() * 1_000_000;
        self.store().deactivate(&person.did, now).unwrap();
    }

    /// Asks a method, with what follows its name in `target`. `headers` are
    /// whole lines.
    pub fn ask(&self, method: &str, target: &str, headers: &str, body: &str) -> Reply {
        let path = format!("/xrpc/{target}");
        send(self.address, &self.host, method, &path, headers, body)
    }

    /// The `Authorization` line of a session of someone's with an app
    /// password.
    pub fn app_password(&self, person: &Person) -> String {
        let account = self.account(person);
        let made = now() * 1_000_000;
        let password = self
            .store()
            .create_app_password(&account, &oauth::unique(), false, made)
            .unwrap();
        let signed_in = self.ask(
            "POST",
            "com.atproto.server.createSession",
            "Content-Type: application/json\r\n",
            &json!({"identifier": person.did, "password": password}).to_string(),
        );
        let access = signed_in.json()["accessJwt"].as_str().unwrap().to_owned();
        format!("Authorization: Bearer {access}\r\n")
    }

    /// Signs someone in to an app with OAuth, with no page: the approval of
    /// `scope` is written straight into the store.
    pub fn sign_in<'a>(&'a self, person: &Person, app: &'a Client, scope: &str) -> Session<'a> {
        app.publish_for_spaces(&self.world, scope);
        let store = self.store();
        let account = self.account(person);
        let made = now() * 1_000_000;
        // A new password each time, since the old one is not kept anywhere.
        let password = store.set_account_password(&account, true, made).unwrap();
        let hash = store.check_account_password(&account, &password).unwrap();
        let now = store.oauth_now(now() * 1_000_000).unwrap();
        let new = NewSession {
            client_id: &app.id,
            client_key: None,
            dpop_jkt: Some(&oauth::thumbprint(&app.key)),
            asked: scope,
            scope,
            redirect_uri: &app.redirect_uri,
            challenge: &app.challenge(),
            refreshes: true,
            expires: solarpds_oauth::session::session_end(now, false),
        };
        let approved = store.approve(&account, &hash.unwrap(), &new, now).unwrap();
        let Approved::Made(id) = approved else {
            panic!("not approved: {approved:?}");
        };
        let kept = Kept::new(&store.secret("oauth").unwrap());
        let code = kept.code(&SessionId::from_bytes(id));
        let form = oauth::form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &app.redirect_uri),
            ("code_verifier", &app.verifier),
            ("client_id", &app.id),
        ]);
        let session = Session {
            server: self,
            app,
            access: String::new(),
        };
        let kind = "Content-Type: application/x-www-form-urlencoded\r\n";
        let tokens = session.call("POST", "/oauth/token", kind, &form).tokens();
        Session {
            access: tokens.access,
            ..session
        }
    }
}

/// An app someone is signed in to.
pub struct Session<'a> {
    /// Their server.
    pub server: &'a Server,
    /// The app.
    pub app: &'a Client,
    /// The access token, or nothing before there is one.
    pub access: String,
}

impl Session<'_> {
    /// Asks for a path with the token, if there is one, and a proof. Told to
    /// use a new nonce, it does so once. `headers` are whole lines.
    pub fn call(&self, method: &str, path: &str, headers: &str, body: &str) -> Reply {
        let server = self.server;
        let once = || {
            let url = format!("https://{}{}", server.host, path.split('?').next().unwrap());
            let access = Some(self.access.as_str()).filter(|access| !access.is_empty());
            let proof = self.app.proof(method, &url, access, json!({}));
            let mut all = format!("DPoP: {proof}\r\n{headers}");
            if let Some(access) = access {
                all += &format!("Authorization: DPoP {access}\r\n");
            }
            self.app
                .heed(send(server.address, &server.host, method, path, &all, body))
        };
        let reply = once();
        if reply.error().1 == "use_dpop_nonce" {
            return once();
        }
        reply
    }

    /// Asks a query, with its parameters in `target`.
    pub fn get(&self, target: &str) -> Reply {
        self.call("GET", &format!("/xrpc/{target}"), "", "")
    }

    /// Asks a procedure that takes JSON.
    pub fn post(&self, nsid: &str, input: &Value) -> Reply {
        let kind = "Content-Type: application/json\r\n";
        let path = format!("/xrpc/{nsid}");
        self.call("POST", &path, kind, &input.to_string())
    }
}

impl Client {
    /// Puts its document where its id says, with `scope` as the most it asks
    /// for.
    pub fn publish_for_spaces(&self, world: &World, scope: &str) {
        world.put(&self.id, self.document(scope).to_string());
    }
}
