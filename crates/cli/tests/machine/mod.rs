//! What the tests of the commands at the machine share: stores, a PLC directory that judges
//! as the reference does and has a clock of its own, and people who change a DID there with
//! keys that they should not have.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::TempDir;
use solarpds_repo::plc::{self, State};
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::{Place, Settling};
use solarpds_store::{Account, Store};
pub use solarpds_testkit::plc::{Asked, Directory, How};
use solarpds_testkit::run;
use std::io::Write;
use std::process::{Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const HOUR: Duration = Duration::from_secs(3600);

/// A rotation key of somebody's own.
pub fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[n; 32]).unwrap()
}

pub fn did_key(n: u8) -> String {
    key(n).public().to_did_key()
}

/// What a run of the program came to.
pub struct Ran {
    pub ok: bool,
    pub said: String,
}

impl Ran {
    fn of(output: &Output) -> Ran {
        let (out, err) = (&output.stdout, &output.stderr);
        Ran {
            ok: output.status.success(),
            said: format!(
                "{}{}",
                String::from_utf8_lossy(out),
                String::from_utf8_lossy(err)
            ),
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
        for words in saying {
            says(&self.said, words);
        }
        self.said
    }
}

/// Holds that something was said.
#[track_caller]
pub fn says(said: &str, words: &str) {
    assert!(said.contains(words), "no {words:?} in:\n{said}");
}

/// What a test has the directory do with a request.
type Twist = Box<dyn Fn(&Directory, &Asked) -> How + Send>;

/// Stores in a folder, and the directory that they go by.
pub struct Scene {
    pub dir: TempDir,
    pub directory: Directory,
    twist: Arc<Mutex<Option<Twist>>>,
}

impl Scene {
    pub fn new(name: &str) -> Scene {
        let dir = TempDir::new(&format!("machine-{name}"));
        drop(Store::open(&dir.file("here.db")).unwrap());
        let twist: Arc<Mutex<Option<Twist>>> = Arc::default();
        let at = twist.clone();
        let directory = Directory::start_with(move |directory, asked| {
            let twist = at.lock().unwrap();
            twist.as_ref().map_or(How::Usual, |it| it(directory, asked))
        });
        Scene {
            dir,
            directory,
            twist,
        }
    }

    /// Has the directory do this with each request from now on.
    pub fn twist(&self, twist: impl Fn(&Directory, &Asked) -> How + Send + 'static) {
        *self.twist.lock().unwrap() = Some(Box::new(twist));
    }

    /// Has it do again what the reference does.
    pub fn straight(&self) {
        *self.twist.lock().unwrap() = None;
    }

    /// Runs the program, with the directory's address after it.
    pub fn run(&self, args: &[&str]) -> Ran {
        self.run_saying(args, "")
    }

    /// The same, with this given to it where it asks.
    pub fn run_saying(&self, args: &[&str], answer: &str) -> Ran {
        let mut all = args.to_vec();
        all.extend(["--plc", &self.directory.url]);
        self.plain(&all, answer)
    }

    /// Runs the program with these words and no others.
    pub fn plain(&self, args: &[&str], answer: &str) -> Ran {
        let mut run = run::command(env!("CARGO_BIN_EXE_solarpds"));
        let run = run.current_dir(&self.dir.0).args(args);
        let run = run.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = run.stderr(Stdio::piped()).spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        // It may have ended before.
        let _ = input.write_all(answer.as_bytes());
        drop(input);
        let ran = Ran::of(&child.wait_with_output().unwrap());
        if std::env::var_os("SHOW").is_some() {
            let said = ran.said.split("usage:").next().unwrap();
            println!("$ solarpds {}\n{said}", args.join(" "));
        }
        ran
    }

    /// Makes an account in a store at `https://<host>`, with these keys above the store's.
    pub fn account(&self, db: &str, handle: &str, host: &str, keys: &[u8]) -> String {
        let keys: Vec<String> = keys.iter().map(|n| did_key(*n)).collect();
        let mut args = vec!["create-account", db, "--handle", handle, "--hostname", host];
        for key in &keys {
            args.extend(["--recovery-key", key]);
        }
        let said = self.run(&args).done();
        let mut words = said.split_whitespace();
        let did = words.find(|word| word.starts_with("did:plc:")).unwrap();
        did.trim_end_matches(',').to_owned()
    }

    pub fn store(&self, db: &str) -> Store {
        Store::open_existing(&self.dir.file(db)).unwrap()
    }

    /// An account as a store has it, and whether it is active.
    pub fn has(&self, db: &str, did: &str) -> (Account, bool) {
        let store = self.store(db);
        let account = store.account(did).unwrap().unwrap();
        let is_active = store.account_status(&account).unwrap().is_none();
        (account, is_active)
    }

    /// The key that an account signs with in a store.
    pub fn signs_with(&self, db: &str, did: &str) -> String {
        let store = self.store(db);
        let account = store.account(did).unwrap().unwrap();
        let key = store.signing_key_public(&account).unwrap().unwrap();
        key.to_did_key()
    }

    /// The newest key that a store signs operations with.
    pub fn store_key(&self, db: &str) -> SigningKey {
        self.store(db).plc_rotation_key().unwrap()
    }

    /// Writes a key to a file, as goat would.
    pub fn key_file(&self, n: u8) -> String {
        let name = format!("{n}.key");
        std::fs::write(self.dir.file(&name), key(n).to_multibase()).unwrap();
        name
    }

    /// Copies a store that nobody has open.
    pub fn copy(&self, from: &str, to: &str) {
        for end in ["", "-wal", "-shm"] {
            let from = self.dir.file(&format!("{from}{end}"));
            let to = self.dir.file(&format!("{to}{end}"));
            let _ = std::fs::remove_file(&to);
            if from.exists() {
                std::fs::copy(from, to).unwrap();
            }
        }
    }

    /// Has somebody change a DID at the directory, after the operation that has this place in
    /// its log, or after the last. Gives what the directory said if it refused.
    pub fn change(
        &self,
        did: &str,
        by: &SigningKey,
        after: Option<usize>,
        change: impl FnOnce(&mut State),
    ) -> Result<(), String> {
        let log = self.directory.log(did);
        let before = &log[after.unwrap_or(log.len() - 1)];
        let mut state = plc::state_of(before).unwrap();
        change(&mut state);
        let prev = plc::cid(before).unwrap();
        let op = plc::sign(&state.operation(Some(&prev)), by).unwrap();
        let taken = self.directory.ledger().take(did, &op);
        taken.map_err(|refusal| refusal.message)
    }

    /// Has somebody end a DID.
    pub fn end(&self, did: &str, by: &SigningKey) {
        let log = self.directory.log(did);
        let prev = plc::cid(log.last().unwrap()).unwrap();
        let op = plc::sign(&plc::tombstone(&prev), by).unwrap();
        self.directory.take(did, &op);
    }

    /// Lets time go by at the directory.
    pub fn later(&self, time: Duration) {
        self.directory.ledger().go_on(time);
    }

    /// Has the look go over a DID in the first store, as the server does every day. Gives what
    /// it found.
    pub fn looks(&self, did: &str) -> Option<String> {
        let store = self.store("here.db");
        let settling = Settling {
            place: Place::Store(&store),
            directory: &self.directory.url,
            read: &|_| Err("nothing is read".to_owned()),
            now: &now,
            say: &|_| {},
            pause: &|_| {},
            until: None,
            answers: None,
        };
        settling.look(did, "https://here.test").unwrap().found
    }

    /// How many operations count for a DID.
    pub fn operations(&self, did: &str) -> usize {
        self.directory.log(did).len()
    }

    /// The rotation keys of a DID.
    pub fn keys(&self, did: &str) -> Vec<String> {
        self.directory.state(did).rotation_keys
    }
}

/// What a thief makes of a DID: at a server of the thief's, and with none of the owner's keys.
pub fn stolen(state: &mut State) {
    let theirs = key(66).public();
    *state = State::new(
        vec![did_key(66)],
        &theirs,
        "taken.example",
        "https://thief.test",
    );
}

/// The time in microseconds.
pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_micros()).unwrap()
}
