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
use std::net::SocketAddr;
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
    /// The server itself, once it runs.
    app: Arc<OnceLock<Arc<Mutex<App>>>>,
    /// Where it listens.
    address: SocketAddr,
}

impl Counted {
    /// One for the test of this name, with a repo in a space elsewhere if it
    /// is to have one.
    fn start(name: &str, with_space: bool) -> Counted {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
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
            app: Arc::default(),
            address: listener.local_addr().unwrap(),
        };
        if with_space {
            counted.write("first");
        }
        let hostname = "pds.test".into();
        let app = App::new(store, Config { hostname }).unwrap();
        let own = counted.rounds.clone();
        let slot = counted.notifier.clone();
        let running = counted.app.clone();
        std::thread::spawn(move || {
            serve_with(listener, app, Limits::default(), |app, memory| {
                let round = move |_: space::Office<'_>| {
                    own.fetch_add(1, Ordering::SeqCst);
                    None
                };
                running.set(app.clone()).ok().unwrap();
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

/// Whether something was written elsewhere is asked with the store in hand,
/// which every other request needs too. A subscriber who sends frame upon frame
/// is answered without that.
#[test]
fn a_subscriber_who_pings_without_end_has_the_store_asked_a_few_times_a_second() {
    use std::io::{Read, Write};
    let here = Counted::start("pings", false);
    let mut stream = TcpStream::connect(here.address).unwrap();
    write!(
        stream,
        "GET /xrpc/com.atproto.sync.subscribeRepos HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\n\
         Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .unwrap();
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    assert!(head.starts_with(b"HTTP/1.1 101"));

    // Pings with nothing in them, masked with nothing, and their answers.
    let ping = [0x89, 0x80, 0, 0, 0, 0];
    let mut pong = [0; 2];
    let mut pongs = [0; 2 * 200];
    let app = here.app.get().unwrap();
    // The first of each round may ask. The other two hundred are answered
    // while the store is in other hands, unless this machine was so slow that
    // the time for the next question had come, so there are several rounds.
    let answered = (0..20).any(|_| {
        stream.set_read_timeout(None).unwrap();
        std::thread::sleep(BETWEEN_QUESTIONS);
        stream.write_all(&ping).unwrap();
        stream.read_exact(&mut pong).unwrap();
        assert_eq!(pong, [0x8a, 0]);
        let held = app.lock().unwrap();
        stream.write_all(&ping.repeat(200)).unwrap();
        stream.set_read_timeout(Some(BETWEEN_QUESTIONS)).unwrap();
        let mut got = 0;
        while let Ok(n @ 1..) = stream.read(&mut pongs[got..]) {
            got += n;
        }
        drop(held);
        // What is left of them comes now.
        stream.set_read_timeout(None).unwrap();
        stream.read_exact(&mut pongs[got..]).unwrap();
        got == pongs.len()
    });
    assert!(answered, "every ping waits for the store");
}
