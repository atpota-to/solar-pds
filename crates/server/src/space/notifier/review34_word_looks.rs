//! A server hears of every commit to its public repos, and asks its desk each time
//! whether there is news. Here it is asked hundreds of times over in every state that
//! a desk can be in, with a whole notifier, and what its thread does is counted: once
//! there is no news any more, no commit wakes it.

use super::hosts::MINUTE_MS;
use super::round::tests::{
    HOME, HOUR_MS, Two, after, is_running, note, owed, refuses, rests, says, settle, two,
};
use crate::oauth_support::now;
use crate::space::caller::tests::Here;
use crate::space_support::{Ill, Over, Person, until};
use solarpds_store::PowerState;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// How many commits to public repos come one after the other.
const COMMITS: usize = 200;

/// Has something be wrong with a server.
type Ails = Box<dyn Fn(&Two)>;

/// Hears of so many commits, and waits each time until the thread has looked at the
/// store if it was woken. Returns how often it was, and how often it looked.
fn commits(here: &Here, commits: usize) -> (u64, u64) {
    let notifier = here.notifier();
    let store = here.server.store();
    let count = || {
        let state = notifier.state();
        (state.pokes, state.desk.looked())
    };
    let before = count();
    for _ in 0..commits {
        notifier.heard(&store);
        // Not until whatever is on its way has been answered, which may be never.
        let has_looked = || {
            let state = notifier.state();
            !state.running || state.seen.max(state.desk.saw()) >= state.pokes
        };
        until("the store is not looked at", has_looked);
    }
    let later = count();
    (later.0 - before.0, later.1 - before.1)
}

/// Holds that hundreds of commits do not wake the server once, nor have it look at the
/// store, while there is nothing on its way and no wait ends.
///
/// When a wait ends the server tries again what waited, and looks at the store before
/// that and after it. A commit that comes just then may be news. If it happens among
/// these, as it may on a busy machine, it is for none of them, and they are counted
/// again once it is over.
fn wakes_for_none(here: &Here, how: &str) {
    for _ in 0..5 {
        settle(here);
        let (is_there, due) = {
            let state = here.notifier().state();
            (state.running, state.desk.next_ms())
        };
        let woken = commits(here, COMMITS);
        // Without a thread there is no wait either.
        if !is_there || due.is_some_and(|due| here.memory.now_ms() < due) {
            let none = (0, 0);
            assert_eq!(woken, none, "{how}: pokes and looks for {COMMITS} commits");
            return;
        }
    }
    panic!("{how}: a wait ends each time that they are counted");
}

/// Ben writes in so many spaces, by commands that say nothing to the server.
fn brings(two: &Two, keeper: &Person, spaces: std::ops::Range<usize>) {
    for n in spaces {
        let space = keeper.space(&format!("s{n}"));
        let path = "com.example.note/one";
        two.away.server.write(&two.ben, &space, path, &note("old"));
    }
}

#[test]
fn with_a_host_that_says_no_in_any_way_no_commit_wakes_the_server() {
    let ills: [(&str, Ails); 7] = [
        (
            "down",
            Box::new(|two| two.world.make("home.test", Ill::Down)),
        ),
        (
            "says that it is not there",
            Box::new(|two| two.world.make("home.test", Ill::Says(530, None))),
        ),
        (
            "asks for a day",
            Box::new(|two| two.world.make("home.test", Ill::Says(503, Some(86_400)))),
        ),
        (
            "believes nobody",
            Box::new(|two| two.world.does(HOME, |_| refuses(401, "BadJwtSignature"))),
        ),
        (
            "has heard too much",
            Box::new(|two| two.world.does(HOME, |_| refuses(429, "RateLimitExceeded"))),
        ),
        (
            "is behind",
            Box::new(|two| two.world.does(HOME, |_| refuses(400, "FutureRev"))),
        ),
        (
            "knows no such thing",
            Box::new(|two| two.world.does(HOME, |_| says(501, "{}"))),
        ),
    ];
    for (how, ail) in ills {
        let two = two();
        ail(&two);
        two.ben_writes("first");
        two.write(&two.bea, "first");
        settle(&two.away);
        for later in [0, 1, 1000, 5000, MINUTE_MS, 10 * MINUTE_MS] {
            two.away.memory.skip_ms(later);
            // The first commit after that time may be news. None of the rest is.
            commits(&two.away, 2);
            wakes_for_none(&two.away, &format!("{how}, {later}"));
        }
        assert_eq!(owed(&two.away).len(), 2, "{how}");
    }
}

/// An hour of a server with somebody it cannot reach, and a commit in every second.
#[test]
fn a_commit_a_second_for_an_hour_is_no_look_a_second() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    two.ben_writes("first");
    settle(&two.away);
    let mut looks = 0;
    for _ in 0..3600 {
        two.away.memory.skip_ms(1000);
        looks += commits(&two.away, 1).1;
    }
    eprintln!("{looks} looks in an hour with a commit in every second");
    // It tries after so many seconds, then minutes, and looks once more after each.
    assert!(looks <= 30, "{looks}");
}

/// More is owed than there is room for, by a host that takes its time and by one
/// that is not there.
#[test]
fn with_no_room_left_no_commit_wakes_the_server() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    brings(&two, &two.ann, 0..40);
    settle(&two.away);
    assert_eq!(owed(&two.away).len(), 40);
    for _ in 0..3 {
        commits(&two.away, 2);
        wakes_for_none(&two.away, "nobody is there");
        two.away.memory.skip_ms(MINUTE_MS);
    }
    two.world.heal("home.test");
    let over = Arc::new(AtomicBool::new(false));
    let over_too = Over(&over);
    let flag = over.clone();
    two.world.does(HOME, move |_| {
        while !flag.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        says(200, "{}")
    });
    two.world.asked();
    two.away.memory.skip_ms(HOUR_MS);
    two.away.notifier().poke();
    until("nobody is told", || two.world.count_asked(HOME) >= 1);
    let going = || two.away.notifier().state().desk.going() > 0;
    until("nothing is on its way", going);
    commits(&two.away, 2);
    // It is never settled while that takes its time.
    let (pokes, looks) = commits(&two.away, COMMITS);
    assert!(
        pokes <= 1 && looks <= 2,
        "it takes its time: {pokes} pokes and {looks} looks for {COMMITS} commits"
    );
    drop(over_too);
    over.store(true, Ordering::SeqCst);
    until("not all of it is told", || owed(&two.away).is_empty());
}

/// The store cannot say what is owed, for a while. It is looked at with every commit
/// for as long, and no more often than before once it can.
#[test]
fn after_a_look_that_failed_no_commit_wakes_the_server_twice() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    two.ben_writes("first");
    settle(&two.away);
    let db = rusqlite::Connection::open(&two.away.server.path).unwrap();
    db.execute_batch("ALTER TABLE space_repo RENAME TO space_repo_gone")
        .unwrap();
    let (_, broken) = commits(&two.away, 20);
    db.execute_batch("ALTER TABLE space_repo_gone RENAME TO space_repo")
        .unwrap();
    eprintln!("{broken} looks for 20 commits while the store is broken");
    commits(&two.away, 2);
    wakes_for_none(&two.away, "after the store was broken");
    // What was held for its host is held still, and is told once that is back.
    assert_eq!(owed(&two.away).len(), 1);
    assert!(two.away.notifier().state().desk.next_ms().is_some());
    two.world.heal("home.test");
    after(&two.away, HOUR_MS);
    until("it is not told", || owed(&two.away).is_empty());
}

/// The clock on the wall goes back by days and forward again, in every power state.
#[test]
fn whatever_the_clock_and_the_power_no_commit_wakes_the_server_twice() {
    let two = two();
    two.world.make("home.test", Ill::Down);
    two.ben_writes("first");
    settle(&two.away);
    let store = two.away.server.store();
    let at = now() * 1_000_000;
    for clock in [now() - 40 * 86_400, now() + 3 * 86_400, now(), 86_400] {
        two.away.set_clock(clock);
        for state in [
            PowerState::Awake,
            PowerState::Thrifty,
            PowerState::WindingDown,
            PowerState::Asleep,
            PowerState::Awake,
            PowerState::Thrifty,
            PowerState::Awake,
        ] {
            store.set_power(state, None, at).unwrap();
            commits(&two.away, 2);
            wakes_for_none(&two.away, &format!("{state:?} with the clock at {clock}"));
            if matches!(state, PowerState::Asleep | PowerState::WindingDown) {
                rests(&two.away);
            }
        }
    }
    assert!(is_running(&two.away));
}
