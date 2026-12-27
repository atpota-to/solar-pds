//! When a relay is asked and what is said of it, with the time made up here,
//! and the thread that asks, over a store in a file.

use super::*;
use crate::oauth_support::TempDir;
use crate::respond::Config;
use crate::serve::{Limits, serve};
use rusqlite::Connection;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{PowerState, RecordWrite, Store};
use solarpds_testkit::Rng;
use std::net::TcpListener;
use std::sync::mpsc;

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);

/// What a relay says that will not.
const NO: &str = "relay.test: 400 no";

/// A relay that has not been asked.
fn relay() -> Relay {
    Relay {
        name: "relay.test".into(),
        ..Relay::default()
    }
}

/// Asks it, at once, and it says yes. Returns what is said of that.
fn yes(relay: &mut Relay, now: Duration, newest: i64) -> Option<String> {
    relay.asked(now, newest, Ok(()), "pds.test")
}

/// Asks it, at once, and it answers with this and not with a yes. Returns what
/// is said of that.
fn no(relay: &mut Relay, now: Duration, newest: i64, why: &str) -> Option<String> {
    let (why, answered) = (why.into(), true);
    relay.asked(now, newest, Err(Failed { why, answered }), "pds.test")
}

/// Asks it, at once, and no answer comes. Returns what is said of that.
fn away(relay: &mut Relay, now: Duration, newest: i64) -> Option<String> {
    let (why, answered) = ("relay.test: connecting: no".into(), false);
    relay.asked(now, newest, Err(Failed { why, answered }), "pds.test")
}

// ── when it is asked ──

#[test]
fn a_relay_is_asked_at_the_start_once_more_and_then_only_for_something_new() {
    let mut it = relay();
    assert_eq!(it.due(0), Some(Duration::ZERO), "it has never been asked");
    yes(&mut it, MINUTE, 7);
    // Its yes may mean nothing, so it is asked once more though nobody writes.
    assert_eq!(it.due(7), Some(21 * MINUTE));
    yes(&mut it, 21 * MINUTE, 7);
    // Now nothing is due, at no time at all, for as long as nobody writes.
    assert_eq!(it.due(7), None);
    // Something is written, whenever that is: twenty minutes after the ask.
    // The numbers of events may jump.
    assert_eq!(it.due(8), Some(41 * MINUTE));
    assert_eq!(it.due(1_790_000_000_000_000), Some(41 * MINUTE));
    // Asked for that, and once more, and there is nothing else.
    yes(&mut it, 41 * MINUTE, 8);
    assert_eq!(it.due(8), Some(61 * MINUTE));
    yes(&mut it, 61 * MINUTE, 8);
    assert_eq!(it.due(8), None);
}

#[test]
fn a_store_with_no_event_yet_is_asked_for_and_so_is_its_first() {
    let mut it = relay();
    yes(&mut it, Duration::ZERO, 0);
    yes(&mut it, 20 * MINUTE, 0);
    assert_eq!(it.due(0), None);
    assert_eq!(it.due(1), Some(40 * MINUTE));
}

#[test]
fn what_is_written_while_a_relay_is_asked_is_asked_for_too() {
    let mut it = relay();
    yes(&mut it, MINUTE, 7);
    // The ask began at event 7 and was over once there were nine.
    yes(&mut it, 21 * MINUTE, 7);
    assert_eq!(it.due(9), Some(41 * MINUTE));
}

/// What is written once it is being asked for has one more ask of its own.
#[test]
fn what_is_written_before_the_one_more_ask_is_followed_by_another() {
    let mut it = relay();
    yes(&mut it, Duration::ZERO, 7);
    yes(&mut it, 20 * MINUTE, 8);
    assert_eq!(it.due(8), Some(40 * MINUTE));
    yes(&mut it, 40 * MINUTE, 8);
    assert_eq!(it.due(8), None);
}

#[test]
fn one_that_fails_is_asked_after_a_minute_then_ten_then_every_hour_without_end() {
    for answers in [false, true] {
        let mut it = relay();
        let fails = |it: &mut Relay, now, newest| match answers {
            true => no(it, now, newest, NO),
            false => away(it, now, newest),
        };
        let mut now = Duration::ZERO;
        let mut waits = Vec::new();
        // Four weeks of it.
        while now < 28 * DAY {
            fails(&mut it, now, 7);
            let due = it.due(7).expect("it is given up");
            waits.push(due - now);
            now = due;
        }
        assert_eq!(waits[..2], [MINUTE, 10 * MINUTE]);
        assert!(waits[2..].iter().all(|wait| *wait == HOUR));
        assert!(waits.len() > 28 * 24);
        // It says yes, is asked once more as after every yes that was long in
        // coming, and is left alone.
        yes(&mut it, now, 7);
        assert_eq!(it.due(7), Some(now + 20 * MINUTE));
        yes(&mut it, now + 20 * MINUTE, 7);
        assert_eq!(it.due(7), None);
        // The next failure begins with a minute again.
        fails(&mut it, now + HOUR, 8);
        assert_eq!(it.due(8), Some(now + HOUR + MINUTE));
    }
}

#[test]
fn what_is_written_while_a_relay_is_away_is_asked_for_once_a_minute_has_gone_by() {
    let mut it = relay();
    for now in [Duration::ZERO, MINUTE, 11 * MINUTE] {
        away(&mut it, now, 7);
    }
    assert_eq!(it.due(7), Some(71 * MINUTE));
    // Something new does not wait for the hour. The time is in the past if
    // the minute is over, which is at once.
    assert_eq!(it.due(8), Some(12 * MINUTE));
    // That fails as well. The waits begin afresh, since whoever has just
    // written should not wait an hour for a relay that is back in five
    // minutes.
    away(&mut it, 30 * MINUTE, 8);
    assert_eq!(it.due(8), Some(31 * MINUTE));
    away(&mut it, 31 * MINUTE, 8);
    assert_eq!(it.due(8), Some(41 * MINUTE));
    away(&mut it, 41 * MINUTE, 8);
    assert_eq!(it.due(8), Some(101 * MINUTE));
}

#[test]
fn what_is_written_while_a_relay_says_no_is_asked_for_after_twenty_minutes() {
    let mut it = relay();
    // The waits that come of themselves are shorter at first, and hold.
    no(&mut it, Duration::ZERO, 7, NO);
    assert_eq!(it.due(8), Some(MINUTE));
    no(&mut it, MINUTE, 8, NO);
    assert_eq!(it.due(9), Some(11 * MINUTE));
    no(&mut it, 11 * MINUTE, 9, NO);
    assert_eq!(it.due(9), Some(71 * MINUTE));
    assert_eq!(it.due(10), Some(31 * MINUTE));
    // Somebody writes all day, and it says no all day.
    let (mut now, mut newest, mut asks) = (31 * MINUTE, 10, 0);
    while now < 31 * MINUTE + DAY {
        no(&mut it, now, newest, NO);
        asks += 1;
        newest += 1;
        now = it.due(newest).unwrap();
    }
    assert_eq!(asks, 24 * 3);
    // It goes away. What is written then is asked for after a minute.
    away(&mut it, now, newest);
    assert_eq!(it.due(newest), Some(now + HOUR));
    assert_eq!(it.due(newest + 1), Some(now + MINUTE));
}

// ── what is said ──

#[test]
fn that_it_was_asked_is_said_the_first_time_and_after_a_failure() {
    let mut it = relay();
    let asked = Some("relay.test was asked to read pds.test".to_owned());
    assert_eq!(yes(&mut it, Duration::ZERO, 1), asked);
    for n in 1..100 {
        assert_eq!(yes(&mut it, n * 20 * MINUTE, i64::from(n) + 1), None);
    }
    assert!(no(&mut it, 2 * DAY, 200, NO).is_some());
    assert_eq!(yes(&mut it, 2 * DAY + MINUTE, 200), asked);
    assert_eq!(yes(&mut it, 2 * DAY + HOUR, 201), None);
}

#[test]
fn a_failure_that_stays_the_same_is_said_once_a_day() {
    let mut it = relay();
    let mut now = Duration::ZERO;
    let mut said = Vec::new();
    while now < 7 * DAY {
        if let Some(line) = no(&mut it, now, 7, NO) {
            assert_eq!(
                line,
                "asking a relay to read this server: relay.test: 400 no; it is asked again until \
                 it says yes"
            );
            said.push(now);
        }
        now = it.due(7).unwrap();
    }
    assert_eq!(said.len(), 7, "{said:?}");
    assert!(said.windows(2).all(|two| two[1] - two[0] >= DAY));
}

#[test]
fn a_failure_that_differs_is_said() {
    let mut it = relay();
    assert!(no(&mut it, Duration::ZERO, 7, NO).is_some());
    assert!(no(&mut it, MINUTE, 7, NO).is_none());
    let line = away(&mut it, 11 * MINUTE, 7).unwrap();
    assert!(line.contains("connecting: no"), "{line}");
    assert!(away(&mut it, 71 * MINUTE, 7).is_none());
}

/// As with the number of a connection in it, which is another each time.
#[test]
fn a_relay_that_words_every_failure_differently_does_not_fill_the_log() {
    let mut it = relay();
    let mut now = Duration::ZERO;
    let mut said = Vec::new();
    for n in 0.. {
        if now >= 7 * DAY {
            break;
        }
        said.extend(no(&mut it, now, 7, &format!("relay.test: 400 no, {n}")));
        now = it.due(7).unwrap();
    }
    assert_eq!(said.len(), 7 * 5);
    // The last of each day says that there may be more.
    for (n, line) in said.iter().enumerate() {
        let last = line.ends_with(
            "; it is asked again until it says yes, and no more of its failures are written here \
             for up to a day",
        );
        assert_eq!(last, n % 5 == 4, "{line}");
    }
}

#[test]
fn one_that_says_yes_and_no_in_turn_does_not_fill_the_log_either() {
    let mut it = relay();
    let mut now = Duration::ZERO;
    let mut said = Vec::new();
    for n in 0i64.. {
        if now >= 7 * DAY {
            break;
        }
        // Somebody writes all the time.
        let line = match n % 2 {
            0 => yes(&mut it, now, n),
            _ => no(&mut it, now, n, NO),
        };
        said.extend(line);
        now = it.due(n + 1).unwrap();
    }
    assert!(said.len() <= 7 * 5 * 2 + 1, "{}", said.len());
    assert!(said.len() > 7 * 5);
}

// ── all of it, at random ──

/// A relay that is there, says no and is gone by turns, and somebody who writes
/// now and then, for some weeks each: whatever happens, every event is asked
/// for, and nothing is asked oftener than it may be.
#[test]
fn whatever_happens_what_is_written_is_asked_for_and_not_too_often() {
    for seed in 0..400 {
        let mut rng = Rng::new(seed);
        let mut it = relay();
        let (mut now, mut newest) = (Duration::ZERO, 0i64);
        // Whether it says yes, says no or is not there.
        let mut mood = rng.below(3);
        // The newest event at its last yes, whether it has said yes twice for
        // that, when it last began to say yes, and when what it lacks was
        // written.
        let (mut told, mut twice, mut back) = (None, false, Duration::ZERO);
        let mut lacks = Some(Duration::ZERO);
        let mut last: Option<(Duration, bool)> = None;
        for _ in 0..500 {
            // Whichever comes first: something happens, or it is due.
            let happens = now + SECOND * u32::try_from(rng.below(3 * 60 * 60)).unwrap();
            let due = it.due(newest);
            let sure = twice && told == Some(newest);
            assert_eq!(due.is_none(), sure, "seed {seed}");
            if let Some(due) = due.filter(|due| *due <= happens) {
                now = now.max(due);
                if let Some((before, well)) = last {
                    let least = if well { 20 * MINUTE } else { MINUTE };
                    assert!(now - before >= least, "seed {seed}: too soon");
                }
                // In time: when the twenty minutes are over, or within the hour
                // of its coming back.
                let late = lacks.map(|lacks| now - lacks.max(back));
                assert!(
                    mood != 0 || late.is_none_or(|late| late <= HOUR),
                    "seed {seed}: too late"
                );
                twice = mood == 0 && last.is_some_and(|(_, yes)| yes) && told == Some(newest);
                last = Some((now, mood == 0));
                match mood {
                    0 => {
                        yes(&mut it, now, newest);
                        (told, lacks) = (Some(newest), None);
                    }
                    1 => drop(no(&mut it, now, newest, NO)),
                    _ => drop(away(&mut it, now, newest)),
                }
                continue;
            }
            now = happens;
            if rng.chance(1, 3) {
                mood = rng.below(3);
                back = now;
            } else {
                newest += 1 + i64::try_from(rng.below(1 << 40)).unwrap();
                lacks = lacks.or(Some(now));
            }
        }
    }
}

// ── with a store ──

/// When everything here is written.
const MADE: u64 = 1_790_000_000_000_000;
/// Who writes it.
const DID: &str = "did:plc:cccccccccccccccccccccccc";

/// A server with one account and relays that say what a test has them say.
struct Here {
    /// Its folder.
    dir: TempDir,
    /// The server, for the test to look at and for what asks.
    app: Arc<Mutex<App>>,
    /// Whether each relay is there and says yes, by its place in the list.
    says: Arc<Mutex<Vec<bool>>>,
    /// Which were asked.
    asked: Arc<Mutex<Vec<String>>>,
    /// What asks them.
    crawl: Crawl,
}

/// A store with the account.
fn store(dir: &TempDir) -> Store {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x31; 32]).unwrap();
    store.create_account(DID, &key, MADE).unwrap();
    store
}

/// Writes a record under this name.
fn write(store: &Store, rkey: &str) {
    let write = RecordWrite::Create {
        collection: "com.example.note",
        rkey,
        record: b"\xa1e$typepcom.example.note",
    };
    assert!(store.write(DID, &[write], MADE).unwrap().seq.is_some());
}

impl Here {
    /// One for the test of this name, with so many relays.
    fn new(name: &str, relays: usize) -> Here {
        let dir = TempDir::new(&format!("crawl-{name}"));
        let hostname = "pds.test".into();
        let app = App::new(store(&dir), Config { hostname }).unwrap();
        let app = Arc::new(Mutex::new(app));
        assert_eq!(expected(&hold(&app), Duration::ZERO), None, "none is asked");
        let says = Arc::new(Mutex::new(vec![true; relays]));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let names: Vec<String> = (0..relays).map(|n| n.to_string()).collect();
        let request = {
            let (app, says, asked) = (app.clone(), says.clone(), asked.clone());
            move |relay: &str| {
                let held = app.try_lock().expect("the store is held while it asks");
                // For however long that takes.
                assert!(expected(&held, 99 * DAY).is_some(), "nobody is expected");
                drop(held);
                asked.lock().unwrap().push(relay.to_owned());
                let says = says.lock().unwrap()[relay.parse::<usize>().unwrap()];
                let (why, answered) = (format!("{relay}: no"), false);
                says.then_some(()).ok_or(Failed { why, answered })
            }
        };
        let crawl = {
            let mut app = hold(&app);
            app.set_crawl(Crawl::new("pds.test", names, Box::new(request)));
            app.take_crawl().unwrap()
        };
        Here {
            dir,
            app,
            says,
            asked,
            crawl,
        }
    }

    /// Everything the thread does at this time before it waits, and how long it
    /// then does.
    fn at(&mut self, now: Duration) -> Option<Duration> {
        loop {
            let wait = self.crawl.turn(&self.app, &|| now);
            if wait != Some(Duration::ZERO) {
                return wait;
            }
        }
    }

    /// After which event a reader begins that comes at this time without a
    /// cursor, or `None` if after the newest.
    fn begins(&self, now: Duration) -> Option<i64> {
        expected(&hold(&self.app), now)
    }

    /// Which relays were asked since this was last asked.
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

#[test]
fn nothing_is_waited_for_once_all_is_asked_for() {
    let mut here = Here::new("idle", 2);
    assert_eq!(here.at(Duration::ZERO), Some(20 * MINUTE));
    assert_eq!(here.asked(), ["0", "1"]);
    // Once more, and then it waits without a time.
    assert_eq!(here.at(20 * MINUTE), None);
    assert_eq!(here.asked(), ["0", "1"]);
    // Woken by something that is no event, as a preference or a reader who has
    // left, it goes back to waiting without a time.
    assert_eq!(here.at(5 * HOUR), None);
    assert!(here.asked().is_empty());
    // By the server's own connection, and by another process.
    write(hold(&here.app).store(), "a");
    assert_eq!(here.at(5 * HOUR), Some(20 * MINUTE));
    assert_eq!(here.asked(), ["0", "1"]);
    write(&Store::open(&here.dir.file("s.db")).unwrap(), "b");
    assert_eq!(here.at(5 * HOUR + MINUTE), Some(19 * MINUTE));
    assert!(here.asked().is_empty());
    assert_eq!(here.at(5 * HOUR + 20 * MINUTE), Some(20 * MINUTE));
    assert_eq!(here.asked(), ["0", "1"]);
    assert_eq!(here.at(5 * HOUR + 40 * MINUTE), None);
    assert_eq!(here.asked(), ["0", "1"]);
}

#[test]
fn a_relay_that_is_away_holds_up_no_other() {
    let mut here = Here::new("two", 2);
    here.says.lock().unwrap()[0] = false;
    assert_eq!(here.at(Duration::ZERO), Some(MINUTE));
    assert_eq!(here.asked(), ["0", "1"]);
    assert_eq!(here.at(MINUTE), Some(10 * MINUTE));
    assert_eq!(here.asked(), ["0"]);
    write(hold(&here.app).store(), "a");
    // The one that is away once its minute is over, the other after its twenty.
    assert_eq!(here.at(MINUTE + SECOND), Some(59 * SECOND));
    assert_eq!(here.at(2 * MINUTE), Some(MINUTE));
    assert_eq!(here.asked(), ["0"]);
    here.says.lock().unwrap()[0] = true;
    assert_eq!(here.at(3 * MINUTE), Some(17 * MINUTE));
    assert_eq!(here.asked(), ["0"]);
    assert_eq!(here.at(20 * MINUTE), Some(3 * MINUTE));
    assert_eq!(here.asked(), ["1"]);
}

#[test]
fn nothing_is_asked_while_writes_are_closed_and_what_is_due_is_when_they_open() {
    let mut here = Here::new("closed", 1);
    let power = |here: &Here, state| {
        let app = hold(&here.app);
        app.store().set_power(state, None, MADE).unwrap();
    };
    for state in [
        PowerState::Waking,
        PowerState::WindingDown,
        PowerState::Asleep,
    ] {
        power(&here, state);
        // Nor does it wait for a time: the word that they open wakes it.
        assert_eq!(here.at(Duration::ZERO), None);
        assert!(here.asked().is_empty(), "asked while {}", state.name());
    }
    power(&here, PowerState::Thrifty);
    assert_eq!(here.at(MINUTE), Some(20 * MINUTE));
    assert_eq!(here.asked(), ["0"]);
    // Something is written, and writes close before it is due.
    write(hold(&here.app).store(), "a");
    assert_eq!(here.at(MINUTE), Some(20 * MINUTE));
    power(&here, PowerState::WindingDown);
    assert_eq!(here.at(21 * MINUTE), None);
    assert!(here.asked().is_empty());
    power(&here, PowerState::Awake);
    assert_eq!(here.at(9 * HOUR), Some(20 * MINUTE));
    assert_eq!(here.asked(), ["0"]);
}

/// The relay's answer is what says that the clock is right, and there may be no other.
#[test]
fn a_write_that_was_refused_for_the_clock_is_asked_for_like_one_that_was_made() {
    let mut here = Here::new("clock", 2);
    here.at(Duration::ZERO);
    here.at(20 * MINUTE);
    here.asked();
    assert_eq!(here.at(5 * HOUR), None);
    let refused = |here: &Here| hold(&here.app).refused_for_clock.set(true);
    refused(&here);
    // One answer is enough, and whatever else was refused before it came.
    assert_eq!(here.at(5 * HOUR), None);
    assert_eq!(here.asked(), ["0"]);
    // Again no sooner than after a write, however many are refused.
    refused(&here);
    assert_eq!(here.at(5 * HOUR + MINUTE), None);
    assert_eq!(here.asked(), ["1"]);
    refused(&here);
    assert_eq!(here.at(5 * HOUR + 2 * MINUTE), Some(18 * MINUTE));
    assert!(here.asked().is_empty());
    // It is away, and there is another write for the clock to be asked for.
    here.says.lock().unwrap()[0] = false;
    assert_eq!(here.at(5 * HOUR + 20 * MINUTE), Some(MINUTE));
    assert_eq!(here.asked(), ["0"]);
    // While writes are closed for want of power nothing is asked for this either.
    refused(&here);
    let power = |here: &Here, state| {
        let app = hold(&here.app);
        app.store().set_power(state, None, MADE).unwrap();
    };
    power(&here, PowerState::WindingDown);
    assert_eq!(here.at(6 * HOUR), None);
    assert!(here.asked().is_empty());
}

/// The store cannot be read for a week.
#[test]
fn a_store_that_cannot_be_read_is_looked_at_again_and_the_log_says_little_of_it() {
    let mut here = Here::new("unread", 1);
    here.at(Duration::ZERO);
    here.asked();
    let outside = Connection::open(here.dir.file("s.db")).unwrap();
    let rename = |from: &str, to: &str| {
        let sql = format!("ALTER TABLE {from} RENAME TO {to}");
        outside.execute_batch(&sql).unwrap();
    };
    rename("power", "gone");
    let (mut now, mut said) = (MINUTE, Vec::new());
    while now < 7 * DAY {
        let wait = here.at(now).expect("nobody looks again");
        assert_eq!(wait, 10 * MINUTE);
        said.extend(here.crawl.looks.said.as_ref().map(|(_, when)| *when));
        now += wait;
    }
    said.dedup();
    assert_eq!(said.len(), 7, "{said:?}");
    rename("gone", "power");
    here.at(now);
    assert_eq!(here.asked(), ["0"]);
}

// ── where a relay begins that comes without a cursor ──

/// It has read nothing here, whatever it has said.
#[test]
fn a_relay_without_a_cursor_is_told_of_all_that_is_kept() {
    let mut here = Here::new("expected", 1);
    let all = hold(&here.app).store().event_range().unwrap().unwrap().0 - 1;
    // Before the first ask it may come by itself, for as long as that takes.
    assert_eq!(here.begins(99 * DAY), Some(all));
    // Also after an ask that failed, since it may have heard it.
    here.says.lock().unwrap()[0] = false;
    here.at(Duration::ZERO);
    assert_eq!(here.begins(Duration::ZERO), Some(all));
    assert_eq!(here.begins(59 * SECOND), Some(all));
    assert_eq!(here.begins(MINUTE), None, "it is expected for ever");
    here.says.lock().unwrap()[0] = true;
    here.at(MINUTE);
    assert_eq!(here.begins(MINUTE), Some(all));
    // Each yes may have meant nothing.
    for (n, rkey) in (1..).zip(["a", "b", "c"]) {
        write(hold(&here.app).store(), rkey);
        let now = MINUTE + n * 20 * MINUTE;
        assert_eq!(here.begins(now), None);
        here.at(now);
        assert_eq!(here.begins(now), Some(all));
    }
}

/// It has given no cursor, so it is not to hear that its cursor is too old.
#[test]
fn a_relay_without_a_cursor_is_told_nothing_of_what_is_trimmed() {
    let mut here = Here::new("expected-trimmed", 1);
    let create = RecordWrite::Create {
        collection: "com.example.note",
        rkey: "a",
        record: b"\xa1e$typepcom.example.note",
    };
    let days_later = MADE + 4 * 24 * 60 * 60 * 1_000_000;
    hold(&here.app)
        .store()
        .write(DID, &[create], days_later)
        .unwrap();
    here.at(Duration::ZERO);
    let begins = here.begins(Duration::ZERO).unwrap();
    let app = hold(&here.app);
    let next = app.store().next_events(begins, 1 << 20).unwrap();
    assert_eq!(next.events.len(), 1, "the account's own are trimmed");
    assert!(!next.missed);
    assert!(app.store().next_events(0, 1 << 20).unwrap().missed);
}

/// Writes that close while the first relay takes its time are closed for the
/// second.
#[test]
fn the_store_is_looked_at_again_before_each_ask() {
    let dir = TempDir::new("crawl-each");
    let hostname = "pds.test".into();
    let app = App::new(store(&dir), Config { hostname }).unwrap();
    let app = Arc::new(Mutex::new(app));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let request = {
        let (outside, asked) = (Store::open(&dir.file("s.db")).unwrap(), asked.clone());
        move |relay: &str| {
            asked.lock().unwrap().push(relay.to_owned());
            outside
                .set_power(PowerState::WindingDown, None, MADE)
                .unwrap();
            Ok(())
        }
    };
    let names = vec!["a".to_owned(), "b".to_owned()];
    let mut crawl = Crawl::new("pds.test", names, Box::new(request));
    while crawl.turn(&app, &|| Duration::ZERO).is_some() {}
    assert_eq!(*asked.lock().unwrap(), ["a"]);
}

/// The thread itself, in a server that starts with writes closed, as with
/// `serve --waking`, and has them opened by another process.
#[test]
fn the_thread_hears_that_writes_are_open() {
    let dir = TempDir::new("crawl-thread");
    let store = store(&dir);
    store.set_power(PowerState::Waking, None, MADE).unwrap();
    let hostname = "pds.test".into();
    let mut app = App::new(store, Config { hostname }).unwrap();
    let (told, asked) = mpsc::channel();
    let path = dir.file("s.db");
    let request = {
        let path = path.clone();
        move |relay: &str| {
            let power = Store::open_existing(&path).unwrap().power().unwrap();
            told.send((relay.to_owned(), power.state)).unwrap();
            Ok(())
        }
    };
    let names = vec!["a".to_owned(), "b".to_owned()];
    app.set_crawl(Crawl::new("pds.test", names, Box::new(request)));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    std::thread::spawn(move || serve(listener, app, Limits::default()));
    let outside = Store::open(&path).unwrap();
    crate::space_support::until("it does not listen", || outside.poke_path().exists());
    outside.set_power(PowerState::Awake, None, MADE).unwrap();
    for name in ["a", "b"] {
        let (relay, state) = asked
            .recv_timeout(crate::space_support::patience())
            .unwrap();
        assert_eq!((relay.as_str(), state), (name, PowerState::Awake));
    }
}
