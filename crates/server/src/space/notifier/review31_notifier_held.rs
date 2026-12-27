//! What is held while another server is asked: nothing. Each stand-in looks,
//! from inside its answer, whether somebody else could have the store and the
//! notifier's own lock at that moment, for each of the things there are to
//! ask, and then keeps the notifier waiting while people go on writing.

use super::round::tests::{
    CHECK, HOME, LATEST, READER, is_at, managed, note, owed, rests, says, settle, two, writers,
};
use crate::oauth_support::now;
use crate::space_support::until;
use serde_json::json;
use solarpds_store::PowerState;
use solarpds_syntax::Tid;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Whether both locks can be had within a moment, which is what whoever has
/// them for a moment leaves free.
fn free(notifier: &super::Notifier) -> bool {
    let began = Instant::now();
    let (mut app, mut state) = (false, false);
    while began.elapsed() < Duration::from_secs(5) && !(app && state) {
        app |= notifier.0.app.try_lock().is_ok();
        state |= notifier.0.state.try_lock().is_ok();
        std::thread::sleep(Duration::from_millis(1));
    }
    app && state
}

#[test]
fn nobody_who_is_asked_holds_up_the_store_or_whoever_pokes() {
    let mut two = two();
    let looks = Arc::new(Mutex::new(Vec::new()));
    let looking = |what: &'static str, here: &crate::space::caller::tests::Here, body: String| {
        let (looks, notifier) = (looks.clone(), here.notifier().clone());
        move |_: &crate::space_support::Asked| {
            looks.lock().unwrap().push((what, free(&notifier)));
            says(200, &body)
        }
    };
    // The host's document, and the host.
    let document = two.ann.document().to_string();
    two.world
        .does(&two.ann.at(), looking("the directory", &two.away, document));
    two.world
        .does(HOME, looking("a host", &two.away, String::new()));
    two.ben_writes("a");
    until("it is not told", || owed(&two.away).is_empty());
    rests(&two.away);
    // Somebody who listens.
    two.listen("secret");
    two.world
        .does(READER, looking("a listener", &two.home, String::new()));
    let known = two.hears_of(&two.ben.did, 1);
    settle(&two.home);
    rests(&two.home);
    // A writer's server, after a start. What the listener looked at is the
    // server before that, which stands still.
    two.world.does(READER, |_| says(200, ""));
    two.home.restart();
    settle(&two.home);
    rests(&two.home);
    two.home.set_clock(now() + 2 * 3600);
    let newer = Tid::from_parts(known.timestamp_micros() + 5, 0).unwrap();
    is_at(&two, newer);
    let body = {
        let there = two.world.asked();
        assert!(there.iter().any(|asked| asked.at.starts_with(LATEST)));
        json!({}).to_string()
    };
    two.world
        .does(LATEST, looking("a writer's server", &two.home, body));
    let store = two.home.server.store();
    for state in [PowerState::Asleep, PowerState::Awake] {
        store.set_power(state, None, now() * 1_000_000).unwrap();
        settle(&two.home);
        rests(&two.home);
    }
    // The app that manages a space.
    let (world, home, _, ben, space) = managed();
    let yes = json!({"read": true, "write": true}).to_string();
    world.does(CHECK, looking("an app", &home, yes));
    let rev = home
        .server
        .write(&ben, &space, "com.example.note/a", &note("a"));
    until("he is not taken", || {
        writers(&home, &space) == [(ben.did.clone(), rev.clone())]
    });
    let looks = looks.lock().unwrap();
    for what in [
        "the directory",
        "a host",
        "a listener",
        "a writer's server",
        "an app",
    ] {
        assert!(looks.contains(&(what, true)), "{what}: {looks:?}");
    }
    assert!(looks.iter().all(|(_, free)| *free), "{looks:?}");
}

/// The host takes its time over the first of five revisions. The other four
/// are written meanwhile, somebody waits for each, and the box begins to wind
/// down and thinks better of it. The host hears of the last of them, and is
/// asked once more and no oftener.
#[test]
fn of_what_is_written_while_a_host_thinks_only_the_last_is_told() {
    let two = two();
    let (asked, go) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (count, may) = (asked.clone(), go.clone());
    two.world.does(HOME, move |_| {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            until("it is not let go", || may.load(Ordering::SeqCst) == 1);
        }
        says(200, "")
    });
    two.ben_writes("0");
    until("nobody is told", || asked.load(Ordering::SeqCst) == 1);
    let notifier = two.away.notifier();
    let store = two.away.server.store();
    let began = Instant::now();
    let mut last = String::new();
    for n in 1..5 {
        last = two.ben_writes(&format!("{n}"));
        let state = [PowerState::WindingDown, PowerState::Awake][n % 2];
        store.set_power(state, None, now() * 1_000_000).unwrap();
        store
            .set_power(PowerState::Awake, None, now() * 1_000_000)
            .unwrap();
        notifier.poke_and_wait(1, Duration::from_millis(200));
    }
    assert!(began.elapsed() < Duration::from_secs(4), "somebody hung");
    go.store(1, Ordering::SeqCst);
    until("it is not told", || owed(&two.away).is_empty());
    rests(&two.away);
    let told = super::round::tests::asked_at(&two.world, HOME);
    let revs: Vec<_> = told.iter().map(|a| a.json["repoRev"].clone()).collect();
    assert_eq!(revs.len(), 2, "{revs:?}");
    assert_eq!(revs[1], last.as_str());
}
