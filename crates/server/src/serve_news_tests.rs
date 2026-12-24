//! When the thread that tells other servers is woken: at the start, and at
//! every word from another process, as long as there is something in the store
//! for it. What it does then is made up here.
#![cfg(unix)]

use super::*;
use crate::oauth_support::TempDir;
use crate::respond::Config;
use crate::space_support::{Person, add, until};
use solarpds_store::Store;
use solarpds_store::space::SpaceWrite;
use solarpds_syntax::{RepoPath, SpaceRef};
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;

/// When everything here is written.
const MADE: u64 = 1_790_000_000_000_000;

/// A server whose notifier does nothing but count how often it looks.
struct Counted {
    /// Its folder.
    _dir: TempDir,
    /// Its store.
    path: PathBuf,
    /// Who lives on it.
    ann: Person,
    /// How often it has looked.
    rounds: Arc<AtomicUsize>,
    /// Its notifier, once it has one.
    notifier: Arc<OnceLock<Notifier>>,
}

impl Counted {
    /// One for the test of this name, with a repo in a space elsewhere if it
    /// is to have one.
    fn start(name: &str, with_space: bool) -> Counted {
        let dir = TempDir::new(&format!("news-{name}"));
        let path = dir.file("s.db");
        let store = Store::open(&path).unwrap();
        let ann = Person::new("ann", "pds.test");
        add(&store, &ann);
        let counted = Counted {
            _dir: dir,
            path,
            ann,
            rounds: Arc::default(),
            notifier: Arc::default(),
        };
        if with_space {
            counted.write("first");
        }
        let hostname = "pds.test".into();
        let app = App::new(store, Config { hostname }).unwrap();
        let own = counted.rounds.clone();
        let slot = counted.notifier.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        std::thread::spawn(move || {
            serve_with(listener, app, Limits::default(), |app, memory| {
                let round = move |_: space::Office<'_>| {
                    own.fetch_add(1, Ordering::SeqCst);
                    None
                };
                let notifier = Notifier::with(app, memory, Box::new(round));
                slot.set(notifier.clone()).unwrap();
                notifier
            })
        });
        let poke_path = counted.store().poke_path();
        until("it does not listen", || poke_path.exists());
        counted
    }

    /// The store, as another process has it.
    fn store(&self) -> Store {
        Store::open(&self.path).unwrap()
    }

    /// Writes to a space elsewhere from another process.
    fn write(&self, rkey: &str) {
        let store = self.store();
        let account = store.account(&self.ann.did).unwrap().unwrap();
        let space = SpaceRef::new("at:space/did:web:else.test/com.example.room/a").unwrap();
        let path = format!("com.example.note/{rkey}");
        let write = SpaceWrite::Put {
            path: RepoPath::new(&path).unwrap(),
            record: b"\xa1e$typepcom.example.note",
        };
        let made = store.space_write(&account, space, &[write], MADE).unwrap();
        assert!(!made.unwrap().told);
    }

    /// Says something to the server that nothing goes with, as when it is
    /// woken.
    fn word(&self) {
        let word = UnixDatagram::unbound().unwrap();
        word.send_to(b"x", self.store().poke_path()).unwrap();
    }

    /// How often it has looked.
    fn rounds(&self) -> usize {
        self.rounds.load(Ordering::SeqCst)
    }
}

#[test]
fn what_is_owed_is_looked_at_when_the_server_starts_and_at_every_word_from_outside() {
    let here = Counted::start("words", true);
    until("nothing is looked at when it starts", || here.rounds() == 1);
    // Nothing is written with these. Each is heard all the same.
    for n in 2..5 {
        here.word();
        until("a word is not heard", || here.rounds() == n);
    }
    // So is `wake`, which is a process of its own.
    let woken = here.store();
    woken.set_power(PowerState::Awake, None, MADE).unwrap();
    until("the server is woken and does not hear of it", || {
        here.rounds() == 5
    });
}

/// Whoever wrote elsewhere meanwhile is to be asked, which nothing in the store
/// says.
#[test]
fn that_an_account_is_active_again_is_heard_of_as_that() {
    let here = Counted::start("active", true);
    until("nothing is looked at when it starts", || here.rounds() == 1);
    here.word();
    // Two that come at once can be heard as one.
    until("a word is not heard", || here.rounds() == 2);
    let store = here.store();
    store.deactivate(&here.ann.did, MADE).unwrap();
    until("nobody hears that she has gone", || here.rounds() == 3);
    let notifier = here.notifier.get().unwrap();
    assert!(!notifier.is_to_ask(), "that she has gone is no reason");
    store.activate(&here.ann.did, MADE).unwrap();
    until("nobody hears of it", || notifier.is_to_ask());
}

#[test]
fn a_store_that_no_space_was_ever_in_wakes_nobody() {
    let here = Counted::start("none", false);
    for _ in 0..3 {
        here.word();
    }
    let store = here.store();
    store.deactivate(&here.ann.did, MADE).unwrap();
    store.activate(&here.ann.did, MADE).unwrap();
    here.store()
        .set_power(PowerState::Awake, None, MADE)
        .unwrap();
    // All of that was heard before this, which comes after it in line.
    here.write("first");
    until("the first write to a space is not heard of", || {
        here.rounds() > 0
    });
    assert_eq!(here.rounds(), 1);
}
