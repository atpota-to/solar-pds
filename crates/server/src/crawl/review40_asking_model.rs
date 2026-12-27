//! Review of asking relays (round 40): the thread's loop, a step at a time, against
//! a model of its own written from the rules in docs/server.md, "asking relays".
//!
//! The thread reads the count, looks at the store, may ask, and waits. Between any
//! two of these, and while a relay takes its time, a random world goes on: somebody
//! writes and the word of it comes later, numbers jump, writes close and open,
//! relays go, come back or say no, and hours go by. Whatever it does, the thread must
//! not be left waiting while something is due that it has had word of, and must ask
//! nothing that is not due.
//!
//! This held when it was written: it is kept for whoever changes the loop. The rules
//! have changed since, and the model with them.
//!
//! [`an_error_of_the_moment_does_not_end_the_tries`] did not hold. The store cannot be
//! read just as a relay that was away is to be tried again. The thread then waited
//! without a time for the next write, so the hourly tries, which are to go on until
//! the relay says yes, were over.

use super::*;
use crate::oauth_support::TempDir;
use crate::respond::{Config, Events};
use rusqlite::Connection;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{PowerState, Store};
use solarpds_testkit::Rng;

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);

/// When everything here is written.
const MADE: u64 = 1_790_000_000_000_000;
/// Who writes it.
const DID: &str = "did:plc:cccccccccccccccccccccccc";

/// What came of an ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    Yes,
    No,
    /// No answer came.
    Nothing,
}

/// An ask, as the model remembers it.
#[derive(Debug, Clone, Copy)]
struct Asked {
    /// When it was over.
    over: Duration,
    /// The newest event as the store was looked at for it.
    newest: i64,
    /// What the relay said.
    said: Said,
}

/// When the relay with these asks behind it is to be asked next.
fn due(asks: &[Asked], newest: i64) -> Option<Duration> {
    let Some(last) = asks.last() else {
        return Some(Duration::ZERO);
    };
    let written = newest > last.newest;
    let yes = |ask: &Asked| ask.said == Said::Yes;
    if yes(last) {
        // Nothing is due once two in a row were yes to the same news.
        let before = asks.iter().rev().nth(1);
        let sure = before.is_some_and(|ask| yes(ask) && ask.newest == last.newest);
        return (written || !sure).then(|| last.over + 20 * MINUTE);
    }
    // The tries that failed in a row, since there was news after one that nothing
    // was said to.
    let tries = 1 + asks
        .windows(2)
        .rev()
        .take_while(|two| {
            let news = two[1].newest > two[0].newest;
            !yes(&two[0]) && !(news && two[0].said == Said::Nothing)
        })
        .count();
    let wait = [MINUTE, 10 * MINUTE, 60 * MINUTE][tries.min(3) - 1];
    Some(
        last.over
            + match last.said {
                Said::Nothing if written => MINUTE,
                Said::No if written => wait.min(20 * MINUTE),
                _ => wait,
            },
    )
}

/// Everything that goes on beside the thread.
struct World {
    rng: Rng,
    now: Duration,
    /// Another process's hold on the store.
    outside: Connection,
    events: Arc<Events>,
    /// What was committed and is still to be told.
    untold: u32,
    newest: i64,
    open: bool,
    /// The two as the thread saw them when it last looked.
    look: (i64, bool),
    /// Whether it has asked for the time since.
    told: bool,
    /// What each relay says to whoever asks, and what it was asked.
    says: Vec<Said>,
    asks: Vec<Vec<Asked>>,
    /// To find it again.
    seed: u64,
}

impl World {
    /// Something happens, which takes no longer than this.
    fn stir(&mut self, most: Duration) {
        let most = u64::try_from(most.as_millis()).unwrap();
        self.now += Duration::from_millis(self.rng.below(most + 1));
        match self.rng.below(12) {
            0..=2 => {
                // By a little, or by as much as a clock that was put right.
                let bits = self.rng.below(45);
                let more = 1 + i64::try_from(self.rng.below(1 << bits)).unwrap();
                self.newest += more;
                self.outside
                    .execute(
                        "UPDATE sqlite_sequence SET seq = seq + ?1 WHERE name = 'event'",
                        [more],
                    )
                    .unwrap();
                self.untold += 1;
            }
            3 => {
                let states = ["awake", "thrifty", "winding-down", "asleep", "waking"];
                let state = states[usize::try_from(self.rng.below(5)).unwrap()];
                self.open = matches!(state, "awake" | "thrifty");
                let n = self
                    .outside
                    .execute("UPDATE power SET state = ?1", [state])
                    .unwrap();
                assert_eq!(n, 1);
                self.untold += 1;
            }
            4..=8 if self.untold > 0 => {
                // One word can stand for several commits.
                self.untold = 0;
                self.events.poke();
            }
            9 => {
                let relay = usize::try_from(self.rng.below(self.says.len() as u64)).unwrap();
                self.says[relay] = says(&mut self.rng);
            }
            // A reader has gone.
            10 => self.events.poke(),
            _ => {}
        }
    }

    /// Fewer things than this happen, each no longer than `most`.
    fn stirs(&mut self, fewer: u64, most: Duration) {
        for _ in 0..self.rng.below(fewer) {
            self.stir(most);
        }
    }

    /// Which relay is due first, and when, if this is the newest event.
    fn first(&self, newest: i64) -> Option<(Duration, usize)> {
        self.asks
            .iter()
            .enumerate()
            .filter_map(|(n, asks)| Some((due(asks, newest)?, n)))
            .min()
    }
}

/// Something for a relay to say.
fn says(rng: &mut Rng) -> Said {
    [Said::Yes, Said::Yes, Said::No, Said::Nothing][usize::try_from(rng.below(4)).unwrap()]
}

/// A store with an account whose power state is there to be changed, and the way
/// to it that another process has.
fn store(dir: &TempDir) -> (App, Connection) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x31; 32]).unwrap();
    store.create_account(DID, &key, MADE).unwrap();
    store.set_power(PowerState::Awake, None, MADE).unwrap();
    let hostname = "pds.test".into();
    let outside = Connection::open(dir.file("s.db")).unwrap();
    outside
        .execute_batch("PRAGMA synchronous = OFF; PRAGMA busy_timeout = 5000")
        .unwrap();
    (App::new(store, Config { hostname }).unwrap(), outside)
}

/// One history. Returns how often a relay was asked.
fn history(dir: &TempDir, app: App, outside: Connection, seed: u64) -> usize {
    let _ = dir;
    let mut rng = Rng::new(seed);
    let relays = 1 + usize::try_from(rng.below(3)).unwrap();
    let events = app.events().clone();
    let newest = app.store().newest_event().unwrap();
    let app = Arc::new(Mutex::new(app));
    let says = (0..relays).map(|_| says(&mut rng)).collect();
    let world = Arc::new(Mutex::new(World {
        rng,
        now: Duration::ZERO,
        outside,
        events: events.clone(),
        untold: 0,
        newest,
        open: true,
        look: (newest, true),
        told: false,
        says,
        asks: vec![Vec::new(); relays],
        seed,
    }));
    let request = {
        let (world, app) = (world.clone(), app.clone());
        move |name: &str| {
            assert!(app.try_lock().is_ok(), "the store is held during a request");
            let mut world = hold(&world);
            let relay: usize = name.parse().unwrap();
            let (newest, open) = world.look;
            assert!(open, "seed {seed}: asked while writes are closed");
            let (when, first) = world.first(newest).unwrap();
            assert!(when <= world.now, "seed {seed}: asked too soon");
            let own = due(&world.asks[relay], newest).unwrap();
            assert_eq!(own, when, "seed {seed}: {first} has waited longer");
            world.stirs(4, 20 * SECOND);
            let said = world.says[relay];
            let over = world.now;
            world.asks[relay].push(Asked { over, newest, said });
            let (why, answered) = ("no".to_owned(), said == Said::No);
            let yes = said == Said::Yes;
            yes.then_some(()).ok_or(Failed { why, answered })
        }
    };
    let names = (0..relays).map(|n| n.to_string()).collect();
    let mut crawl = Crawl::new("pds.test", names, Box::new(request));
    // What is said is not looked at here, and would fill the test's output.
    for relay in &mut crawl.relays {
        relay.failures.lines = LINES;
        relay.failures.day = 10_000 * DAY;
    }
    for _ in 0..500 {
        // As in `start`.
        let seen = events.count();
        hold(&world).stirs(3, SECOND);
        let looked = {
            let mut world = hold(&world);
            world.look = (world.newest, world.open);
            world.told = false;
            world.now
        };
        // The first time it asks for the time it has just looked at the store: much
        // may happen there, and the word of it come before it waits.
        let clock = || {
            let mut world = hold(&world);
            if !std::mem::replace(&mut world.told, true) {
                world.stirs(4, SECOND);
            }
            world.now
        };
        let wait = crawl.turn(&app, &clock);
        hold(&world).stirs(3, SECOND);
        // Here it waits.
        let from = hold(&world).now;
        let mut world = hold(&world);
        loop {
            let ends = wait.map(|wait| from + wait);
            if events.count() != seen || ends.is_some_and(|ends| world.now >= ends) {
                break;
            }
            if world.untold == 0 {
                let first = world
                    .first(world.newest)
                    .filter(|_| world.open)
                    .map(|(when, _)| when);
                match (first, ends) {
                    (None, None) => {}
                    (Some(first), Some(ends)) => {
                        // Late by no more than what went on since it looked.
                        let late = ends.checked_sub(first);
                        let late = late.unwrap_or_else(|| panic!("seed {}: too soon", world.seed));
                        assert!(late <= from - looked, "seed {}: {late:?}", world.seed);
                    }
                    (first, ends) => panic!(
                        "seed {}: due at {first:?}, and it waits until {ends:?}",
                        world.seed
                    ),
                }
            }
            // Until something happens, or its time is over.
            let mut most = 20 * MINUTE;
            if let Some(ends) = ends {
                most = most.min(ends - world.now);
            }
            world.stir(most);
        }
    }
    let world = hold(&world);
    world.asks.iter().map(Vec::len).sum()
}

#[test]
fn whatever_goes_on_beside_it_the_thread_never_waits_past_what_is_due() {
    let mut asked = 0;
    for seed in 0..32 {
        let dir = TempDir::new(&format!("review40-asking-{seed}"));
        let (app, outside) = store(&dir);
        asked += history(&dir, app, outside, seed);
    }
    assert!(asked > 2000, "{asked}");
}

/// A store that cannot be read for a moment, as when an SD card fails one read.
#[test]
fn an_error_of_the_moment_does_not_end_the_tries() {
    let dir = TempDir::new("review40-asking-error");
    let (app, outside) = store(&dir);
    let app = Mutex::new(app);
    let asked = Arc::new(Mutex::new(0));
    let request = {
        let asked = asked.clone();
        move |_: &str| {
            *hold(&asked) += 1;
            let (why, answered) = ("no".to_owned(), false);
            Err(Failed { why, answered })
        }
    };
    let mut crawl = Crawl::new("pds.test", vec!["relay.test".into()], Box::new(request));
    // The relay is away. It is tried, and is to be tried again in a minute.
    assert_eq!(crawl.turn(&app, &|| Duration::ZERO), Some(Duration::ZERO));
    assert_eq!(crawl.turn(&app, &|| Duration::ZERO), Some(MINUTE));
    // Just then the store cannot be read, and right afterwards it can.
    outside
        .execute_batch("ALTER TABLE power RENAME TO gone")
        .unwrap();
    let wait = crawl.turn(&app, &|| MINUTE);
    outside
        .execute_batch("ALTER TABLE gone RENAME TO power")
        .unwrap();
    // Nobody writes. However long it is, it has to look again of its own accord.
    assert!(
        wait.is_some(),
        "the relay has not said yes, and is not asked again until somebody writes"
    );
}
