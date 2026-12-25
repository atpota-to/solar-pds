//! When a relay is asked and what is said of it, with the time made up here,
//! and the thread that asks, over a store in a file.

use super::*;
use crate::oauth_support::TempDir;
use crate::respond::Config;
use crate::serve::{Limits, serve};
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

/// Asks it, at once, and it fails like this. Returns what is said of that.
fn no(relay: &mut Relay, now: Duration, newest: i64, why: &str) -> Option<String> {
    relay.asked(now, newest, Err(why.into()), "pds.test")
}

// ── when it is asked ──

#[test]
fn a_relay_is_asked_at_the_start_and_then_only_for_something_new() {
    let mut it = relay();
    assert_eq!(it.due(0), Some(Duration::ZERO), "it has never been asked");
    yes(&mut it, MINUTE, 7);
    // Nothing is due, at no time at all, for as long as nobody writes.
    assert_eq!(it.due(7), None);
    // Something is written, whenever that is: twenty minutes after the ask.
    // The numbers of events may jump.
    assert_eq!(it.due(8), Some(21 * MINUTE));
    assert_eq!(it.due(1_790_000_000_000_000), Some(21 * MINUTE));
    // Asked for that, and there is nothing more.
    yes(&mut it, 21 * MINUTE, 8);
    assert_eq!(it.due(8), None);
    assert_eq!(it.due(9), Some(41 * MINUTE));
}

#[test]
fn a_store_with_no_event_yet_is_asked_for_and_so_is_its_first() {
    let mut it = relay();
    yes(&mut it, Duration::ZERO, 0);
    assert_eq!(it.due(0), None);
    assert_eq!(it.due(1), Some(20 * MINUTE));
}

#[test]
fn what_is_written_while_a_relay_is_asked_is_asked_for_too() {
    let mut it = relay();
    // The ask began at event 7 and was over once there were nine.
    yes(&mut it, MINUTE, 7);
    assert_eq!(it.due(9), Some(21 * MINUTE));
}

#[test]
fn one_that_fails_is_asked_after_a_minute_then_ten_then_every_hour_without_end() {
    let mut it = relay();
    let mut now = Duration::ZERO;
    let mut waits = Vec::new();
    // Four weeks of it.
    while now < 28 * DAY {
        no(&mut it, now, 7, NO);
        let due = it.due(7).expect("it is given up");
        waits.push(due - now);
        now = due;
    }
    assert_eq!(waits[..2], [MINUTE, 10 * MINUTE]);
    assert!(waits[2..].iter().all(|wait| *wait == HOUR));
    assert!(waits.len() > 28 * 24);
    // It says yes, and is left alone.
    yes(&mut it, now, 7);
    assert_eq!(it.due(7), None);
    // The next failure begins with a minute again.
    no(&mut it, now + HOUR, 8, NO);
    assert_eq!(it.due(8), Some(now + HOUR + MINUTE));
}

#[test]
fn what_is_written_while_a_relay_is_away_is_asked_for_once_a_minute_has_gone_by() {
    let mut it = relay();
    for now in [Duration::ZERO, MINUTE, 11 * MINUTE] {
        no(&mut it, now, 7, NO);
    }
    assert_eq!(it.due(7), Some(71 * MINUTE));
    // Something new does not wait for the hour. The time is in the past if
    // the minute is over, which is at once.
    assert_eq!(it.due(8), Some(12 * MINUTE));
    // That fails as well. The waits begin afresh, since whoever has just
    // written should not wait an hour for a relay that is back in five
    // minutes.
    no(&mut it, 30 * MINUTE, 8, NO);
    assert_eq!(it.due(8), Some(31 * MINUTE));
    no(&mut it, 31 * MINUTE, 8, NO);
    assert_eq!(it.due(8), Some(41 * MINUTE));
    no(&mut it, 41 * MINUTE, 8, NO);
    assert_eq!(it.due(8), Some(101 * MINUTE));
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
    let line = no(&mut it, 11 * MINUTE, 7, "relay.test: connecting: no").unwrap();
    assert!(line.contains("connecting: no"), "{line}");
    assert!(no(&mut it, 71 * MINUTE, 7, "relay.test: connecting: no").is_none());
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

/// A relay that is there and gone by turns, and somebody who writes now and
/// then, for some weeks each: whatever happens, every event is asked for, and
/// nothing is asked oftener than it may be.
#[test]
fn whatever_happens_what_is_written_is_asked_for_and_not_too_often() {
    for seed in 0..400 {
        let mut rng = Rng::new(seed);
        let mut it = relay();
        let (mut now, mut newest) = (Duration::ZERO, 0i64);
        let mut there = rng.chance(1, 2);
        // The newest event a relay that said yes had been asked for, when it
        // last came back, and when what it lacks was written.
        let (mut told, mut back, mut lacks) = (None, Duration::ZERO, Some(Duration::ZERO));
        let mut last: Option<(Duration, bool)> = None;
        for _ in 0..500 {
            // Whichever comes first: something happens, or it is due.
            let happens = now + SECOND * u32::try_from(rng.below(3 * 60 * 60)).unwrap();
            let due = it.due(newest);
            assert_eq!(due.is_none(), told == Some(newest), "seed {seed}");
            if let Some(due) = due.filter(|due| *due <= happens) {
                now = now.max(due);
                if let Some((before, well)) = last {
                    let least = if well { 20 * MINUTE } else { MINUTE };
                    assert!(now - before >= least, "seed {seed}: too soon");
                }
                // In time: when the twenty minutes are over, or within the hour
                // of its coming back.
                let since = lacks.unwrap().max(back);
                assert!(!there || now - since <= HOUR, "seed {seed}: too late");
                last = Some((now, there));
                if there {
                    yes(&mut it, now, newest);
                    (told, lacks) = (Some(newest), None);
                } else {
                    no(&mut it, now, newest, NO);
                }
                continue;
            }
            now = happens;
            if rng.chance(1, 3) {
                there = !there;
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
    /// What each relay answers, by its place in the list: whether it says yes.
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
        let says = Arc::new(Mutex::new(vec![true; relays]));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let names: Vec<String> = (0..relays).map(|n| n.to_string()).collect();
        let request = {
            let (app, says, asked) = (app.clone(), says.clone(), asked.clone());
            move |relay: &str| {
                assert!(app.try_lock().is_ok(), "the store is held while it asks");
                asked.lock().unwrap().push(relay.to_owned());
                let says = says.lock().unwrap()[relay.parse::<usize>().unwrap()];
                says.then_some(()).ok_or_else(|| format!("{relay}: no"))
            }
        };
        Here {
            dir,
            app,
            says,
            asked,
            crawl: Crawl::new("pds.test", names, Box::new(request)),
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

    /// Which relays were asked since this was last asked.
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

#[test]
fn nothing_is_waited_for_once_all_is_asked_for() {
    let mut here = Here::new("idle", 2);
    assert_eq!(here.at(Duration::ZERO), None);
    assert_eq!(here.asked(), ["0", "1"]);
    // Woken by something that is no event, as a preference or a reader who has
    // left, it goes back to waiting without a time.
    assert_eq!(here.at(5 * HOUR), None);
    assert!(here.asked().is_empty());
    // By the server's own connection, and by another process.
    write(hold(&here.app).store(), "a");
    assert_eq!(here.at(5 * HOUR), None);
    assert_eq!(here.asked(), ["0", "1"]);
    write(&Store::open(&here.dir.file("s.db")).unwrap(), "b");
    assert_eq!(here.at(5 * HOUR + MINUTE), Some(19 * MINUTE));
    assert!(here.asked().is_empty());
    assert_eq!(here.at(5 * HOUR + 20 * MINUTE), None);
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
    assert_eq!(here.at(20 * MINUTE), None);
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
    assert_eq!(here.at(MINUTE), None);
    assert_eq!(here.asked(), ["0"]);
    // Something is written, and writes close before it is due.
    write(hold(&here.app).store(), "a");
    assert_eq!(here.at(MINUTE), Some(20 * MINUTE));
    power(&here, PowerState::WindingDown);
    assert_eq!(here.at(21 * MINUTE), None);
    assert!(here.asked().is_empty());
    power(&here, PowerState::Awake);
    assert_eq!(here.at(9 * HOUR), None);
    assert_eq!(here.asked(), ["0"]);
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
        let (relay, state) = asked.recv_timeout(crate::space_support::LONG).unwrap();
        assert_eq!((relay.as_str(), state), (name, PowerState::Awake));
    }
}
