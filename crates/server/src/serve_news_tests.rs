//! When the thread that tells other servers is woken: at the start, and at
//! every word from another process. What it does then is made up here.
#![cfg(unix)]

use super::*;
use crate::oauth_support::TempDir;
use crate::respond::Config;
use solarpds_store::Store;
use std::os::unix::net::UnixDatagram;
use std::sync::atomic::AtomicUsize;

/// Waits until something is so.
fn until(what: &str, so: impl Fn() -> bool) {
    let began = Instant::now();
    while !so() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn what_is_owed_is_looked_at_when_the_server_starts_and_at_every_word_from_outside() {
    let dir = TempDir::new("news");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let poke_path = store.poke_path();
    let hostname = "pds.test".into();
    let app = App::new(store, Config { hostname }).unwrap();
    let rounds = Arc::new(AtomicUsize::new(0));
    let own = rounds.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    std::thread::spawn(move || {
        serve_with(listener, app, Limits::default(), |app, memory| {
            let round = move |_: space::Office<'_>| {
                own.fetch_add(1, Ordering::SeqCst);
                None
            };
            Notifier::with(app, memory, Box::new(round))
        })
    });
    let rounds = |n: usize| rounds.load(Ordering::SeqCst) == n;
    until("nothing is looked at when it starts", || rounds(1));
    until("it does not listen", || poke_path.exists());
    // Nothing is written with these, as when a server is woken. Each is
    // heard all the same.
    let word = UnixDatagram::unbound().unwrap();
    for n in 2..5 {
        word.send_to(b"x", &poke_path).unwrap();
        until("a word is not heard", || rounds(n));
    }
    // So is `wake`, which is a process of its own.
    let made = 1_790_000_000_000_000;
    let woken = Store::open(&path).unwrap();
    woken.set_power(PowerState::Awake, None, made).unwrap();
    until("the server is woken and does not hear of it", || rounds(5));
}
