//! What the tests called review32_chaos share: three servers in processes of
//! their own with clocks of their own, the people on them, a directory, an app
//! that says who may do what in a space, and those who keep copies.
//!
//! Each server asks everything of a stand-in that is its own, as the example
//! `oauth-standin` does, so what goes from whom to whom is known, can be held
//! up and can be lost. Hours go by at once: see `clock.c`, which the test
//! compiles and every process here is started with, the test itself included.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing
)]

pub mod net;
pub mod reader;

use crate::common::TempDir;
use crate::mover::{Directory, Pds, Reply as DoorReply};
use crate::space_support::Person;
use crate::space_support::oauth::{self, Client, Reply, Tokens};
use net::Net;
use serde_json::{Value, json};
use solarpds_oauth::tokens::{Kept, SessionId};
use solarpds_repo::plc;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::{Approved, NewSession, Store};
use solarpds_testkit::run;
use std::collections::BTreeMap;
use std::fs::File;
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How many servers there are.
pub const SERVERS: usize = 3;
/// How many people live on each at first.
pub const PEOPLE: [usize; SERVERS] = [3, 3, 2];
/// The app that says who may do what in the spaces it manages.
pub const APP: &str = "did:web:app.test#access";
/// What everybody lets their app do.
pub const SCOPE: &str = "atproto space:com.example.room?authority=*&collection=*\
     &action=read&action=create&action=update&action=delete\
     &manage=create&manage=update&manage=delete";
/// The collection people write in.
pub const NOTE: &str = "com.example.note";

/// The name of a server.
pub fn host(n: usize) -> String {
    format!("s{n}.test")
}

/// The time of day in seconds, by the test's own clock, which is right.
pub fn now() -> u64 {
    oauth::now()
}

// ── Clocks ──

/// A clock that can be moved: see `clock.c`.
pub struct Clock {
    file: File,
    pub path: PathBuf,
    /// How far ahead the time of day is, in milliseconds.
    pub day: i64,
    /// How far ahead the clock is that nobody sets.
    pub up: i64,
}

impl Clock {
    /// One that has not been moved.
    pub fn new(path: PathBuf) -> Clock {
        let file = File::options()
            .create(true)
            .write(true)
            .read(true)
            .truncate(false)
            .open(&path)
            .unwrap();
        let clock = Clock {
            file,
            path,
            day: 0,
            up: 0,
        };
        clock.restless(true);
        clock.write();
        clock
    }

    /// Has it show what it is set to.
    pub fn write(&self) {
        let mut bytes = self.day.to_ne_bytes().to_vec();
        bytes.extend(self.up.to_ne_bytes());
        self.file.write_all_at(&bytes, 0).unwrap();
    }

    /// Whether whoever waits looks at it now and then.
    pub fn restless(&self, yes: bool) {
        self.file
            .write_all_at(&i64::from(yes).to_ne_bytes(), 16)
            .unwrap();
    }

    /// Has time go by.
    pub fn pass(&mut self, ms: i64) {
        self.day += ms;
        self.up += ms;
        self.write();
    }
}

/// Starts this very test again inside its own clock, and says whether that has
/// been done: then the caller is outside and has nothing more to do.
pub fn outside(name: &str) -> bool {
    if std::env::var_os("CHAOS_LIBRARY").is_some() {
        return false;
    }
    if run::is_emulated() {
        println!(
            "not run: the clock is moved inside the program, and an emulator's is not its own"
        );
        return true;
    }
    let dir = TempDir::new(&format!("chaos-clock-{name}"));
    let library = dir.file("clock.so");
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/review32_chaos/clock.c");
    let made = Command::new("cc")
        .args(["-O1", "-shared", "-fPIC", "-o"])
        .arg(&library)
        .arg(source)
        .status()
        .unwrap();
    assert!(made.success(), "the clock was not compiled");
    let clock = Clock::new(dir.file("clock"));
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("LD_PRELOAD", &library)
        .env("CHAOS_LIBRARY", &library)
        .env("CHAOS_CLOCK", &clock.path)
        .status()
        .unwrap();
    assert!(status.success(), "see above");
    true
}

/// The clock this process goes by.
pub fn own_clock() -> Clock {
    Clock::new(std::env::var_os("CHAOS_CLOCK").unwrap().into())
}

/// Has a command started with another clock than the test's.
fn by(command: &mut Command, clock: &Clock) {
    command.env("CHAOS_CLOCK", &clock.path);
}

// ── A server ──

/// The server, if this process was started to be one. It goes on until it is
/// killed.
pub fn be_a_server() {
    let Ok(what) = std::env::var("CHAOS_SERVER") else {
        return;
    };
    let mut words = what.split(' ');
    let mut next = || words.next().unwrap().to_owned();
    let (store, hostname, stand_in) = (next(), next(), next());
    let store = Store::open_existing(Path::new(&store)).unwrap();
    let mut app = App::new(store, Config { hostname }).unwrap();
    assert!(app.set_outside(Box::new(net::StandIn(stand_in))));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    println!("listening on {}", listener.local_addr().unwrap());
    panic!("{}", serve(listener, app, Limits::default()));
}

/// What a process takes just now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    /// How many threads it has.
    pub threads: usize,
    /// How often each was given the processor, by the thread's number.
    pub turns: BTreeMap<u32, u64>,
    /// What they are called.
    pub names: Vec<String>,
    /// The memory that is its own, in KiB.
    pub anon_kib: u64,
}

/// A server of the test.
pub struct Server {
    pub n: usize,
    pub db: PathBuf,
    pub clock: Clock,
    pub log: PathBuf,
    child: Option<Child>,
    /// Whether it was put to sleep before it was stopped.
    pub asleep: bool,
    /// How often it was started.
    pub starts: usize,
}

impl Server {
    /// Whether it runs.
    pub fn runs(&self) -> bool {
        self.child.is_some()
    }

    /// A field of `/proc/<pid>/<file>`, or of one of its threads.
    fn field(text: &str, name: &str) -> u64 {
        let line = text.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|rest| rest.trim_start_matches(':').split_whitespace().next())
            .map_or(0, |n| n.parse().unwrap())
    }

    /// What it takes.
    pub fn taken(&self) -> Taken {
        let id = self.child.as_ref().unwrap().id();
        let status = std::fs::read_to_string(format!("/proc/{id}/status")).unwrap();
        let (mut turns, mut names) = (BTreeMap::new(), Vec::new());
        for task in std::fs::read_dir(format!("/proc/{id}/task")).unwrap() {
            let task = task.unwrap();
            let number = task.file_name().into_string().unwrap().parse().unwrap();
            let Ok(text) = std::fs::read_to_string(task.path().join("status")) else {
                continue;
            };
            let all = Server::field(&text, "voluntary_ctxt_switches")
                + Server::field(&text, "nonvoluntary_ctxt_switches");
            turns.insert(number, all);
            let name = text.lines().next().unwrap_or_default();
            names.push(name.trim_start_matches("Name:").trim().to_owned());
        }
        Taken {
            threads: turns.len(),
            turns,
            names,
            anon_kib: Server::field(&status, "RssAnon"),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

// ── People ──

/// Someone with an account.
pub struct Someone {
    pub n: usize,
    pub name: String,
    pub did: String,
    /// Which server they live on.
    pub home: usize,
    /// Whether their account is active there.
    pub active: bool,
    /// Their keys and names as their server has them.
    pub person: Person,
    /// The app they are signed in to.
    pub login: Option<(Client, Tokens)>,
    /// What their account password comes to, by the server.
    hash: BTreeMap<usize, [u8; 32]>,
    /// On which servers they have had an account.
    pub been: Vec<usize>,
    /// How often they have moved.
    pub moved: usize,
}

/// Why somebody was not answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoAnswer(pub String);

/// The whole of it.
pub struct World {
    pub dir: TempDir,
    pub net: Arc<Net>,
    pub directory: Directory,
    pub servers: Vec<Server>,
    pub people: Vec<Someone>,
    /// The test's own clock.
    pub clock: Clock,
    /// Whether everything that happens is printed.
    pub loud: bool,
    /// Whether whoever has moved writes something in their public repo then.
    /// Until they do it is signed by where they were before, and they cannot
    /// move in anywhere (`review32_chaos_twice.rs`).
    pub sign_anew: bool,
    seed: u8,
}

/// What every world begins with: stores with accounts in them, made once by
/// the program.
pub struct Template {
    dir: TempDir,
    logs: Vec<(String, solarpds_drisl::Value)>,
    people: Vec<(String, String, usize, [u8; 32])>,
}

impl Template {
    /// Makes the accounts.
    pub fn new() -> Template {
        let dir = TempDir::new("chaos-template");
        let directory = Directory::start();
        let mut people = Vec::new();
        for (home, count) in PEOPLE.iter().enumerate() {
            let db = format!("s{home}.db");
            drop(Store::open(&dir.file(&db)).unwrap());
            for i in 0..*count {
                let name = format!("{}{}", ["ann", "bea", "cat"][home], i);
                let handle = format!("{name}.{}", host(home));
                let did = crate::mover::make_account(&dir, &db, &handle, &host(home), &directory);
                let store = Store::open(&dir.file(&db)).unwrap();
                people.push((name, did.clone(), home, new_hash(&store, &did)));
            }
        }
        let logs = people
            .iter()
            .flat_map(|(_, did, ..)| directory.log(did).into_iter().map(|op| (did.clone(), op)))
            .collect();
        Template { dir, logs, people }
    }
}

/// Gives an account a new password, and what it comes to.
fn new_hash(store: &Store, did: &str) -> [u8; 32] {
    let account = store.account(did).unwrap().unwrap();
    let made = now() * 1_000_000;
    let password = store.set_account_password(&account, false, made).unwrap();
    store
        .check_account_password(&account, &password)
        .unwrap()
        .unwrap()
}

/// Copies a folder.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), &to).unwrap();
        }
    }
}

/// Someone as a store has them.
pub fn person(store: &Store, did: &str) -> Person {
    let account = store.account(did).unwrap().unwrap();
    let kem = store.kem_key(&account).unwrap().unwrap();
    let kem = SigningKey::from_bytes(Curve::P256, &kem).unwrap();
    // A server gives nobody the key it signs with. The test plays the
    // authority of a space that takes credentials back, and needs it.
    let db = rusqlite::Connection::open(store.path()).unwrap();
    let key: Vec<u8> = db
        .query_row(
            "SELECT signing_key FROM account WHERE did = ?1",
            [did],
            |r| r.get(0),
        )
        .unwrap();
    let public = store.signing_key_public(&account).unwrap().unwrap();
    let key: [u8; 32] = key[key.len() - 32..].try_into().unwrap();
    let key = [Curve::K256, Curve::P256]
        .into_iter()
        .filter_map(|curve| SigningKey::from_bytes(curve, &key).ok())
        .find(|key| key.public() == public)
        .unwrap();
    Person {
        did: did.into(),
        handle: account.handle.unwrap_or_default(),
        host: String::new(),
        key,
        kem,
    }
}

/// How a server is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// Its power is cut.
    Killed,
    /// It winds down first, as a box in a garden does each evening.
    Asleep,
}

impl World {
    /// A new one, with every server running and everybody signed in.
    pub fn new(template: &Template, clock: Clock, seed: u64, loud: bool) -> World {
        let dir = TempDir::new(&format!("chaos-{seed}"));
        copy(&template.dir.0, &dir.0);
        let directory = Directory::start();
        for (did, op) in &template.logs {
            directory.take(did, op.clone());
        }
        let net = Net::new(directory.clone());
        let servers = (0..SERVERS)
            .map(|n| Server {
                n,
                db: dir.file(&format!("s{n}.db")),
                clock: Clock::new(dir.file(&format!("s{n}.clock"))),
                log: dir.file(&format!("s{n}.log")),
                child: None,
                asleep: false,
                starts: 0,
            })
            .collect();
        let mut world = World {
            dir,
            net,
            directory,
            servers,
            people: Vec::new(),
            clock,
            loud,
            sign_anew: true,
            seed: seed as u8,
        };
        world.clock.day = 0;
        world.clock.write();
        for (n, (name, did, home, hash)) in template.people.iter().enumerate() {
            let person = person(&world.store(*home), did);
            world.people.push(Someone {
                n,
                name: name.clone(),
                did: did.clone(),
                home: *home,
                active: true,
                person,
                login: None,
                hash: BTreeMap::from([(*home, *hash)]),
                been: vec![*home],
                moved: 0,
            });
        }
        for n in 0..SERVERS {
            world.start(n);
        }
        world.pass(Duration::from_secs(2));
        world
    }

    /// Says what happens, if anybody wants to know.
    pub fn say(&self, what: impl std::fmt::Display) {
        if self.loud {
            println!(
                "{:>7} {}",
                self.clock.day / 1000,
                self.short(&what.to_string())
            );
        }
    }

    /// The same with people's names in the place of their DIDs, and rooms
    /// without all that they have in common.
    pub fn short(&self, what: &str) -> String {
        let mut what = what.replace("/com.example.room/", "/");
        for one in &self.people {
            what = what.replace(&one.did, &one.name);
        }
        what.replace("com.example.note", "note")
    }

    /// Someone's name.
    pub fn name(&self, did: &str) -> String {
        let found = self.people.iter().find(|one| one.did == did);
        found.map_or(did.to_owned(), |one| one.name.clone())
    }

    /// A server's store, opened a second time.
    pub fn store(&self, n: usize) -> Store {
        Store::open_existing(&self.dir.file(&format!("s{n}.db"))).unwrap()
    }

    /// On which server someone's DID says they live, and is taken to.
    pub fn home(&self, did: &str) -> usize {
        let at = self.directory.endpoint(did);
        (0..SERVERS)
            .find(|n| at == format!("https://{}", host(*n)))
            .unwrap_or_else(|| panic!("{did} lives at {at}"))
    }

    /// The same, and how often they have moved: the directory has every place
    /// they have been.
    pub fn homes(&self, did: &str) -> (usize, usize) {
        let moved = self.people.iter().find(|one| one.did == did);
        (self.home(did), moved.map_or(0, |one| one.moved))
    }

    // ── Time ──

    /// Has some time go by for everybody.
    pub fn pass(&mut self, time: Duration) {
        let ms = i64::try_from(time.as_millis()).unwrap();
        self.clock.day += ms;
        self.clock.write();
        for server in &mut self.servers {
            server.clock.pass(ms);
        }
    }

    /// Sets a server's time of day, this many seconds from what is right.
    pub fn set_clock(&mut self, n: usize, ahead_secs: i64) {
        self.servers[n].clock.day = self.clock.day + ahead_secs * 1000;
        self.servers[n].clock.write();
    }

    /// How far a server's time of day is from what is right, in seconds.
    pub fn off(&self, n: usize) -> i64 {
        (self.servers[n].clock.day - self.clock.day) / 1000
    }

    /// Waits until nobody has asked anybody anything for a moment.
    pub fn quiet(&self) {
        let began = Instant::now();
        self.net.stir();
        // A thread that waits for its time looks at the clock 66 times a
        // second.
        while !self.net.quiet_for(Duration::from_millis(70)) {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "there is no end to it"
            );
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    // ── Servers ──

    /// Starts a server.
    pub fn start(&mut self, n: usize) {
        let server = &mut self.servers[n];
        assert!(server.child.is_none(), "it runs");
        server.starts += 1;
        let stand_in = self.net.stand_in(n);
        let said_before = std::fs::read(&server.log).map_or(0, |log| log.len());
        let log = File::options()
            .create(true)
            .append(true)
            .open(&server.log)
            .unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "a_server", "--nocapture", "--test-threads=1"])
            .env(
                "CHAOS_SERVER",
                format!("{} {} {stand_in}", server.db.display(), host(n)),
            )
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        by(&mut command, &server.clock);
        server.child = Some(command.spawn().unwrap());
        let began = Instant::now();
        let address: SocketAddr = loop {
            let log = std::fs::read(&server.log).unwrap();
            let new = String::from_utf8_lossy(&log[said_before..]).into_owned();
            let line = new
                .split_inclusive('\n')
                .find_map(|line| line.strip_suffix('\n')?.split("listening on ").nth(1));
            if let Some(address) = line {
                break address.trim().parse().unwrap();
            }
            assert!(began.elapsed() < Duration::from_secs(30), "no start: {new}");
            std::thread::sleep(Duration::from_millis(3));
        };
        self.net.put_server(n, Some(address));
        if std::mem::take(&mut self.servers[n].asleep) {
            let said = self.command(n, &["wake", &format!("s{n}.db"), "--trust-clock"]);
            assert!(said.is_ok(), "{said:?}");
        }
    }

    /// Stops a server.
    pub fn stop(&mut self, n: usize, how: Stop) {
        if how == Stop::Asleep {
            let said = self.command(n, &["wind-down", &format!("s{n}.db")]);
            assert!(said.is_ok(), "{said:?}");
            self.servers[n].asleep = true;
        }
        let mut child = self.servers[n].child.take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        self.net.put_server(n, None);
    }

    /// Takes a copy of a server's store as `docs/power.md` says: once it is
    /// wound down, its file and nothing else, since nobody here has blobs.
    pub fn copy_store(&mut self, n: usize) {
        self.stop(n, Stop::Asleep);
        let copy = self.servers[n].db.with_extension("copy");
        std::fs::copy(&self.servers[n].db, copy).unwrap();
        self.start(n);
    }

    /// Puts that copy back and does what is to be done then, in the order the
    /// same page gives.
    pub fn put_back(&mut self, n: usize) {
        if self.servers[n].runs() {
            self.stop(n, Stop::Killed);
        }
        self.set_clock(n, 0);
        let db = self.servers[n].db.clone();
        for beside in ["db-wal", "db-shm"] {
            let _ = std::fs::remove_file(db.with_extension(beside));
        }
        std::fs::copy(db.with_extension("copy"), &db).unwrap();
        self.servers[n].asleep = false;
        let name = format!("s{n}.db");
        for args in [
            &["wake", &name, "--trust-clock"][..],
            &["spaces", "check", &name],
            &["spaces", "renew", &name, "--trust-clock"],
        ] {
            let said = self.command(n, args);
            assert!(said.is_ok(), "{args:?}: {said:?}");
        }
        for one in &mut self.people {
            if one.home == n {
                one.hash.remove(&n);
                one.login = None;
            }
        }
        self.start(n);
    }

    /// Runs the program on a server's machine, by its clock.
    pub fn command(&self, n: usize, args: &[&str]) -> Result<String, String> {
        let mut command = crate::mover::solarpds(&self.dir, args);
        by(&mut command, &self.servers[n].clock);
        let done = command.output().unwrap();
        let said = crate::mover::Ran::of(&done);
        if said.ok {
            Ok(said.said)
        } else {
            Err(said.said)
        }
    }

    // ── People ──

    /// Signs someone in to an app of theirs where they live.
    pub fn sign_in(&mut self, who: usize) -> Result<(), NoAnswer> {
        let mut said = self.sign_in_at(who, 0);
        // A server whose clock was ahead goes by the latest time it knows of,
        // and here the page is not asked, which would do the same.
        for ahead in [405, 3605] {
            if said.as_ref().is_err_and(|why| why.0.contains("expired")) {
                said = self.sign_in_at(who, ahead);
            }
        }
        said
    }

    /// The same, approved so many seconds from now.
    fn sign_in_at(&mut self, who: usize, ahead: u64) -> Result<(), NoAnswer> {
        let home = self.people[who].home;
        let store = self.store(home);
        let did = self.people[who].did.clone();
        let hash = *self.people[who]
            .hash
            .entry(home)
            .or_insert_with(|| new_hash(&store, &did));
        // Neither nothing but noughts nor nothing but ones is a key.
        self.seed = self.seed % 250 + 1;
        let mut client = Client::public(self.seed);
        client.id = format!("https://app{who}.example.com/client.json");
        client.redirect_uri = format!("https://app{who}.example.com/callback");
        self.net
            .put_document(&client.id, client.document(SCOPE).to_string());
        let account = store.account(&did).unwrap().unwrap();
        let now = store.oauth_now((now() + ahead) * 1_000_000).unwrap();
        let new = NewSession {
            client_id: &client.id,
            client_key: None,
            dpop_jkt: Some(&oauth::thumbprint(&client.key)),
            asked: SCOPE,
            scope: SCOPE,
            redirect_uri: &client.redirect_uri,
            challenge: &client.challenge(),
            refreshes: true,
            expires: solarpds_oauth::session::session_end(now, false),
        };
        let approved = store.approve(&account, &hash, &new, now);
        let id = match approved {
            Ok(Approved::Made(id)) => id,
            other => return Err(NoAnswer(format!("not approved: {other:?}"))),
        };
        let code = Kept::new(&store.secret("oauth").unwrap()).code(&SessionId::from_bytes(id));
        let form = oauth::form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &client.redirect_uri),
            ("code_verifier", &client.verifier),
            ("client_id", &client.id),
        ]);
        let reply = self.at_oauth(home, &client, "/oauth/token", &form)?;
        if reply.status != 200 {
            return Err(NoAnswer(format!(
                "no token: {} {}",
                reply.status,
                reply.text()
            )));
        }
        self.people[who].login = Some((client, reply.tokens()));
        Ok(())
    }

    /// Signs someone's app out.
    pub fn sign_out(&mut self, who: usize) {
        let home = self.people[who].home;
        if let Some((client, tokens)) = self.people[who].login.take() {
            let form = oauth::form(&[("token", &tokens.refresh), ("client_id", &client.id)]);
            let _ = self.at_oauth(home, &client, "/oauth/revoke", &form);
        }
    }

    /// Whether someone is signed in.
    pub fn is_in(&self, who: usize) -> bool {
        self.people[who].login.is_some()
    }

    /// Asks one of the endpoints of OAuth.
    fn at_oauth(
        &self,
        n: usize,
        client: &Client,
        path: &str,
        form: &str,
    ) -> Result<Reply, NoAnswer> {
        let once = || {
            let url = format!("https://{}{path}", host(n));
            let proof = client.proof("POST", &url, None, json!({}));
            let headers =
                format!("DPoP: {proof}\r\nContent-Type: application/x-www-form-urlencoded\r\n");
            self.net
                .ask_server(n, 90, "POST", path, &headers, form.as_bytes())
                .map(|reply| client.heed(reply))
        };
        let reply = once()?;
        if reply.error().1 == "use_dpop_nonce" {
            return once();
        }
        Ok(reply)
    }

    /// Asks someone's own server something for them, by the app they are
    /// signed in to. Its token is changed for a new one if it has run out.
    pub fn as_someone(
        &mut self,
        who: usize,
        method: &str,
        path: &str,
        body: &Value,
    ) -> Result<Reply, NoAnswer> {
        let home = self.people[who].home;
        if self.people[who].login.is_none() {
            return Err(NoAnswer("not signed in".into()));
        }
        for refreshed in [false, true] {
            let (client, tokens) = self.people[who].login.as_ref().unwrap();
            let url = format!("https://{}{}", host(home), path.split('?').next().unwrap());
            let once = || {
                let proof = client.proof(method, &url, Some(&tokens.access), json!({}));
                let mut headers =
                    format!("DPoP: {proof}\r\nAuthorization: DPoP {}\r\n", tokens.access);
                let mut bytes = Vec::new();
                if !body.is_null() {
                    headers += "Content-Type: application/json\r\n";
                    bytes = body.to_string().into_bytes();
                }
                self.net
                    .ask_server(home, 10 + who, method, path, &headers, &bytes)
                    .map(|reply| client.heed(reply))
            };
            let mut reply = once()?;
            if reply.error().1 == "use_dpop_nonce" {
                reply = once()?;
            }
            if reply.status != 401 || refreshed {
                return Ok(reply);
            }
            let form = oauth::form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &tokens.refresh),
                ("client_id", &client.id),
            ]);
            let again = self.at_oauth(home, client, "/oauth/token", &form)?;
            if again.status != 200 {
                self.people[who].login = None;
                return Ok(reply);
            }
            let tokens = again.tokens();
            self.people[who].login.as_mut().unwrap().1 = tokens;
        }
        unreachable!()
    }

    /// Asks a method of spaces that takes JSON, for someone.
    pub fn post(&mut self, who: usize, nsid: &str, body: &Value) -> Result<Reply, NoAnswer> {
        self.as_someone(who, "POST", &format!("/xrpc/com.atproto.{nsid}"), body)
    }

    /// Has several people ask for something at the same time, each for one
    /// thing after the other, and kills a server in the midst of it if one is
    /// given, so many microseconds on. Whoever's token has run out is told so
    /// and asks no more.
    pub fn post_at_once(
        &mut self,
        asks: &[(usize, &'static str, Value)],
        kill: Option<(usize, u64)>,
    ) -> Vec<Result<Reply, NoAnswer>> {
        let net = &self.net;
        let mut victim = kill.map(|(n, micros)| (self.servers[n].child.take().unwrap(), micros));
        let mut answers: Vec<_> = asks.iter().map(|_| None).collect();
        std::thread::scope(|scope| {
            let mut asking = Vec::new();
            for one in &mut self.people {
                let who = one.n;
                asking.push(scope.spawn(move || {
                    let mine = asks.iter().enumerate().filter(|(_, ask)| ask.0 == who);
                    let told = mine.map(|(n, (_, nsid, body))| {
                        let Some((client, tokens)) = &one.login else {
                            return (n, Err(NoAnswer("not signed in".into())));
                        };
                        let path = format!("/xrpc/com.atproto.{nsid}");
                        let url = format!("https://{}{path}", host(one.home));
                        let once = || {
                            let proof = client.proof("POST", &url, Some(&tokens.access), json!({}));
                            let headers = format!(
                                "DPoP: {proof}\r\nAuthorization: DPoP {}\r\nContent-Type: \
                                 application/json\r\n",
                                tokens.access
                            );
                            let body = body.to_string();
                            let (path, body) = (path.as_str(), body.as_bytes());
                            net.ask_server(one.home, 10 + who, "POST", path, &headers, body)
                                .map(|reply| client.heed(reply))
                        };
                        let mut reply = once();
                        if reply
                            .as_ref()
                            .is_ok_and(|one| one.error().1 == "use_dpop_nonce")
                        {
                            reply = once();
                        }
                        (n, reply)
                    });
                    told.collect::<Vec<_>>()
                }));
            }
            if let Some((child, micros)) = &mut victim {
                std::thread::sleep(Duration::from_micros(*micros));
                child.kill().unwrap();
                child.wait().unwrap();
            }
            for (n, told) in asking.into_iter().flat_map(|one| one.join().unwrap()) {
                answers[n] = Some(told);
            }
        });
        answers.into_iter().map(Option::unwrap).collect()
    }

    /// Asks a query, for someone.
    pub fn get(
        &mut self,
        who: usize,
        nsid: &str,
        parameters: &[(&str, &str)],
    ) -> Result<Reply, NoAnswer> {
        let path = format!("/xrpc/com.atproto.{nsid}?{}", oauth::form(parameters));
        self.as_someone(who, "GET", &path, &Value::Null)
    }

    // ── Moving ──

    /// The server someone lives on, as the program sees it that moves them. The
    /// test plays this end on the server's own store, since `move-in` fetches from a
    /// server that sends a code, and this one sends none. From one Solar PDS to another
    /// `move-out` is the command, which `move_between.rs` holds.
    pub fn door(&self, who: usize) -> Pds {
        let from = self.people[who].home;
        Pds::start(&self.dir, &format!("s{from}"), &self.directory)
    }

    /// Moves someone to another server with the real command, and says what it
    /// said. The first run copies, and the second goes the rest of the way.
    pub fn move_in(
        &mut self,
        who: usize,
        to: usize,
        door: &Pds,
        the_rest: bool,
    ) -> Result<String, String> {
        let did = self.people[who].did.clone();
        let handle = self.people[who].person.handle.clone();
        let (db, name) = (format!("s{to}.db"), host(to));
        let mut args = vec![
            "move-in",
            &db,
            "--from",
            &door.url,
            "--handle",
            &handle,
            "--password",
            "the-password",
            "--hostname",
            &name,
            "--plc",
            &self.directory.url,
        ];
        if the_rest {
            args.extend(["--token", "12345-ABCDE"]);
        }
        let mut said = self.command(to, &args);
        // Whoever comes back to where they lived once has a copy there of what
        // they had then. What they have now is to take its place.
        let word = "--replace-space ";
        let mut named: Vec<String> = Vec::new();
        for more in said
            .as_ref()
            .err()
            .into_iter()
            .flat_map(|why| why.split(word).skip(1))
        {
            named.push(more.split_whitespace().next().unwrap().to_owned());
        }
        named.sort_unstable();
        named.dedup();
        if !named.is_empty() {
            for space in &named {
                args.extend(["--replace-space", space]);
            }
            said = self.command(to, &args);
        }
        let said = said?;
        if the_rest {
            self.moved(who, &did, to);
        }
        Ok(said)
    }

    /// The same with the command of the server they leave. They must never have
    /// been at the other.
    pub fn move_out(&mut self, who: usize, to: usize) -> Result<String, String> {
        let (did, from) = (self.people[who].did.clone(), self.people[who].home);
        let handle = self.people[who].person.handle.clone();
        let door = Pds::start(&self.dir, &format!("s{to}"), &self.directory);
        let (at, directory, of, named) = (
            door.clone(),
            self.directory.clone(),
            did.clone(),
            handle.clone(),
        );
        door.twist(move |req| match req.nsid.as_str() {
            "com.atproto.identity.getRecommendedDidCredentials" => {
                let mut said: Value = serde_json::from_slice(&at.answer(req).body).unwrap();
                said["alsoKnownAs"] = json!([format!("at://{named}")]);
                said["services"]["atproto_pds"]["endpoint"] =
                    json!(format!("https://{}", host(to)));
                Some(DoorReply::json(&said))
            }
            "com.atproto.server.activateAccount" => {
                let mut doc = Vec::new();
                assert!(plc::document(&of, &directory.state(&of)).encode(&mut doc));
                let (store, now) = (at.store(), now() * 1_000_000);
                store.activate_as(&of, Some(&named), &doc, now).unwrap();
                Some(DoorReply::nothing())
            }
            _ => None,
        });
        let args = [
            "move-out",
            "--yes",
            &format!("s{from}.db"),
            &did,
            "--to",
            &door.url,
            "--password",
            "the-password",
            "--handle",
            &handle,
            "--address-in-did",
            &format!("https://{}", host(to)),
            "--plc",
            &self.directory.url,
        ];
        let said = self.command(from, &args)?;
        self.moved(who, &did, to);
        Ok(said)
    }

    /// Notes that someone lives somewhere else now.
    fn moved(&mut self, who: usize, did: &str, to: usize) {
        assert_eq!(self.home(did), to, "they did not move");
        let person = person(&self.store(to), did);
        let one = &mut self.people[who];
        one.person = person;
        one.home = to;
        one.moved += 1;
        one.login = None;
        if !one.been.contains(&to) {
            one.been.push(to);
        }
        if self.sign_anew {
            let note = self.dir.file("note.json");
            let text = json!({"$type": NOTE, "text": "here I am"}).to_string();
            std::fs::write(&note, text).unwrap();
            let (db, note) = (format!("s{to}.db"), note.to_str().unwrap());
            self.command(to, &["write", &db, did, "create", NOTE, note])
                .unwrap();
        }
    }
}
