//! Somebody who keeps a space moves in to this server and out again, over and
//! over, while a neighbour here writes in the space: whenever all is told that
//! is owed, the space's host, wherever it is, has the neighbour's last write.
//!
//! The other server is another store, which stands in for any that keeps to the
//! proposal. Who is told what goes by the answers that `sending.rs` acts on.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use rusqlite::Connection;
use solarpds_space::Policy;
use solarpds_store::space::{CameFrom, Outcome, Owed, SpaceError};
use solarpds_store::{Account, PowerState, Store};
use solarpds_syntax::{Did, Tid};
use solarpds_testkit::Rng;
use space_support::{ALICE, BOB, START, account, put, record, space, uri};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SECOND: u64 = 1_000_000;
const ANYONE: &str = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
const MANAGED: &str =
    r#"{"$type":"com.atproto.managedspace.policy","managingApp":"did:web:app.test#space"}"#;

/// One of the two servers.
struct Server {
    db: PathBuf,
    store: Store,
    /// The keeper's account there.
    alice: Account,
    /// The neighbour's: only on the server at hand.
    bob: Option<Account>,
    /// How far its clock is ahead, in microseconds.
    ahead: u64,
}

/// Word on its way, or its answer on its way back.
struct Sent {
    owed: Owed,
    outcome: Outcome,
}

/// What can go wrong on top of a plain move.
#[derive(Clone, Copy, Debug, Default)]
struct Ways {
    /// Something happens between a copy being taken and being brought in.
    gap: bool,
    /// The other server's clock is up to four minutes ahead.
    skew: bool,
    /// Answers come late.
    late: bool,
    /// The server stops and starts.
    restarts: bool,
    /// Writes are closed for a while.
    sleeps: bool,
    /// The other server cannot be reached now and then.
    fails: bool,
    /// An app says who may write, which it does of everybody.
    asks: bool,
    /// The keeper takes the neighbour out of the writers now and then.
    strikes: bool,
}

struct World {
    here: Server,
    there: Server,
    /// Whether the directory names this server for the keeper.
    is_here: bool,
    now: u64,
    sent: VecDeque<Sent>,
    ways: Ways,
    rng: Rng,
    space: String,
    n: u64,
    log: Vec<String>,
    /// What `space_copy_since` said before the last copy.
    since: Option<Tid>,
    /// Whether the neighbour was taken out and has not written since.
    struck: bool,
    _dir: TempDir,
}

fn policy(json: &str) -> Policy {
    Policy::read(&solarpds_drisl::from_json(json.as_bytes()).unwrap()).unwrap()
}

impl World {
    fn new(seed: u64, ways: Ways) -> World {
        // Two tests can be at the same seed at once.
        static WORLDS: AtomicU64 = AtomicU64::new(0);
        let n = WORLDS.fetch_add(1, Ordering::Relaxed);
        let dir = TempDir::new(&format!("moves-{seed}-{n}"));
        let mut rng = Rng::new(seed);
        let open = |name: &str, bob: bool, ahead: u64| {
            let db = dir.file(name);
            let store = Store::open(&db).unwrap();
            let alice = account(&store, ALICE, true);
            let bob = bob.then(|| account(&store, BOB, true));
            Server {
                db,
                store,
                alice,
                bob,
                ahead,
            }
        };
        let ahead = if ways.skew {
            rng.below(240 * SECOND)
        } else {
            0
        };
        let (here, there) = (open("here.db", true, 0), open("there.db", false, ahead));
        here.store.deactivate(ALICE, START).unwrap();
        let space_uri = uri(ALICE, "own");
        there
            .store
            .space_create(
                &there.alice,
                space(&space_uri),
                &policy(if ways.asks { MANAGED } else { ANYONE }),
                START + ahead,
            )
            .unwrap();
        World {
            here,
            there,
            is_here: false,
            now: START + SECOND,
            sent: VecDeque::new(),
            ways,
            rng,
            space: space_uri,
            n: 0,
            log: Vec::new(),
            since: None,
            struck: false,
            _dir: dir,
        }
    }

    fn say(&mut self, what: String) {
        let at = (self.now - START) as f64 / 1e6;
        self.log.push(format!("{at:.3} {what}"));
    }

    /// The neighbour writes.
    fn write(&mut self) {
        self.n += 1;
        let bytes = record("com.example.note", &format!("n {}", self.n), &[]);
        let bob = self.here.bob.as_ref().unwrap();
        let done = self.here.store.space_write(
            bob,
            space(&self.space),
            &[put("com.example.note/a", &bytes)],
            self.now,
        );
        match done {
            Ok(done) => {
                let done = done.unwrap();
                self.struck = false;
                self.say(format!("wrote {} told {}", done.rev, done.told));
            }
            Err(SpaceError::Store(solarpds_store::Error::WritesClosed)) => {}
            Err(e) => panic!("{e}"),
        }
    }

    /// The host at a server hears word of a repo.
    fn hears(&self, at: &Server, did: &str, rev: Tid, data: &[u8; 32]) -> Outcome {
        let hosted = at.store.hosted_space(space(&self.space)).unwrap();
        if at.store.account_status(&at.alice).unwrap().is_some() {
            return Outcome::Again;
        }
        let Some(hosted) = hosted else {
            return Outcome::Refused;
        };
        let now = self.now + at.ahead;
        match at.store.space_wrote(
            &hosted,
            hosted.policy(),
            Did::new(did).unwrap(),
            rev,
            data,
            now,
        ) {
            Ok(_) => Outcome::Told,
            Err(SpaceError::NoSpace | SpaceError::MayNotWrite) => Outcome::Refused,
            Err(SpaceError::FutureRev) => Outcome::Again,
            Err(e) => panic!("{e}"),
        }
    }

    /// Everything that is owed is said once.
    fn tell(&mut self, sure: bool) {
        for owed in self.here.store.space_owed(usize::MAX).unwrap() {
            let Some(owed) = self.here.store.space_still_owed(&owed).unwrap() else {
                continue;
            };
            let (outcome, whom) = match &owed {
                Owed::Judge { did, rev, data, .. } => {
                    (self.hears(&self.here, did, *rev, data), "here")
                }
                // A server does not ask itself over the network.
                Owed::Repo { .. } if self.is_here => (Outcome::Again, "nowhere"),
                Owed::Repo { .. } if !sure && self.ways.fails && self.rng.chance(1, 3) => {
                    (Outcome::Again, "nobody")
                }
                Owed::Repo { did, rev, data, .. } => {
                    (self.hears(&self.there, did, *rev, data), "there")
                }
                Owed::Listener { .. } => panic!("nobody listens"),
            };
            let (Owed::Repo { rev, .. } | Owed::Judge { rev, .. }) = &owed else {
                continue;
            };
            self.say(format!("told {rev} to {whom}: {outcome:?}"));
            self.sent.push_back(Sent { owed, outcome });
        }
        if sure || !self.ways.late || self.rng.chance(1, 2) {
            self.answers();
        }
    }

    /// The answers come.
    fn answers(&mut self) {
        while let Some(Sent { owed, outcome }) = self.sent.pop_front() {
            self.here
                .store
                .space_outcome(&owed, outcome, self.now)
                .unwrap();
        }
    }

    /// Some of what goes on all the time.
    fn meanwhile(&mut self) {
        for _ in 0..self.rng.below(4) {
            self.now += self.rng.below(3 * SECOND);
            match self.rng.below(8) {
                0..=2 => self.write(),
                3..=5 => self.tell(false),
                6 if self.ways.restarts => {
                    self.sent.clear();
                    self.here.store = Store::open_existing(&self.here.db).unwrap();
                    self.say("started again".into());
                    self.tell(false);
                }
                7 if self.ways.sleeps => {
                    self.power(PowerState::Asleep);
                    self.answers();
                    self.now += self.rng.below(60 * SECOND);
                    self.power(PowerState::Awake);
                }
                _ => {}
            }
        }
        self.now += 1;
    }

    fn power(&mut self, state: PowerState) {
        self.here.store.set_power(state, None, self.now).unwrap();
        self.say(format!("{state:?}"));
    }

    /// The store as `solarpds` has it open, which moves an account while the
    /// server runs.
    fn program(&self) -> Store {
        Store::open_existing(&self.here.db).unwrap()
    }

    fn copied(&self, from: &Server) -> Vec<u8> {
        let hosted = from
            .store
            .hosted_space(space(&self.space))
            .unwrap()
            .unwrap();
        let mut out = Vec::new();
        from.store.space_meta_export(&hosted, &mut out).unwrap();
        out
    }

    /// The policy, the members and the writers, copied and brought in.
    fn bring(&mut self, in_here: bool) {
        let to = if in_here { &self.here } else { &self.there };
        let since = Store::open_existing(&to.db)
            .unwrap()
            .space_copy_since(space(&self.space), self.now + to.ahead)
            .unwrap();
        let copy = self.copied(if in_here { &self.there } else { &self.here });
        self.say("copied".into());
        if self.ways.gap {
            self.meanwhile();
        }
        let to = if in_here { &self.here } else { &self.there };
        let store = Store::open_existing(&to.db).unwrap();
        store
            .space_meta_import_from(
                &to.alice,
                space(&self.space),
                &mut &copy[..],
                CameFrom {
                    server: "https://old.example.com",
                    repo_follows: false,
                    since: Some(since),
                    listed: None,
                },
                self.now + to.ahead,
            )
            .unwrap();
        self.say(format!("brought in, here: {in_here}"));
        self.meanwhile();
    }

    /// As `move-in` goes: once without a code, and once with one.
    fn move_in(&mut self) {
        self.bring(true);
        self.bring(true);
        self.is_here = true;
        self.say("the directory names this server".into());
        self.meanwhile();
        self.program().activate(ALICE, self.now).unwrap();
        self.say("active here".into());
        self.meanwhile();
        self.there.store.deactivate(ALICE, self.now).unwrap();
        self.there.store.spaces_left(&self.there.alice).unwrap();
    }

    /// As `move-out` goes: the account is switched off here first.
    fn move_out(&mut self) {
        self.program().deactivate(ALICE, self.now).unwrap();
        self.say("switched off here".into());
        self.meanwhile();
        self.bring(false);
        self.is_here = false;
        self.say("the directory names the other server".into());
        self.meanwhile();
        self.there
            .store
            .activate(ALICE, self.now + self.there.ahead)
            .unwrap();
        self.say("active there".into());
        self.meanwhile();
        self.program().spaces_left(&self.here.alice).unwrap();
        self.say("let go of here".into());
    }

    /// Switched off for a while and on again, where it is.
    fn rest(&mut self) {
        for _ in 0..1 + self.rng.below(3) {
            self.program().deactivate(ALICE, self.now).unwrap();
            self.say("off".into());
            self.meanwhile();
            self.program().activate(ALICE, self.now).unwrap();
            self.say("on".into());
            self.meanwhile();
        }
    }

    /// The keeper takes the neighbour out, wherever the space is.
    fn strike(&mut self) {
        let at = if self.is_here {
            &self.here
        } else {
            &self.there
        };
        let Some(hosted) = at.store.hosted_space(space(&self.space)).unwrap() else {
            return;
        };
        let bob = Did::new(BOB).unwrap();
        let done = at
            .store
            .space_writer_remove(&hosted, bob, self.now + at.ahead)
            .unwrap();
        if done.is_some() {
            self.struck = true;
            self.say("struck".into());
        }
    }

    /// When all is told, the host has the last of what the neighbour wrote. Or
    /// it does not have the neighbour, whom the keeper took out and who has not
    /// written since.
    fn check(&mut self) -> Result<(), String> {
        for _ in 0..12 {
            self.now += 60 * SECOND;
            self.answers();
            self.tell(true);
        }
        let owed = self.here.store.space_owed(usize::MAX).unwrap();
        assert!(owed.is_empty(), "{owed:?}");
        let bob = self.here.bob.as_ref().unwrap();
        let head = self.here.store.space_head(bob, space(&self.space)).unwrap();
        let Some(head) = head else {
            return Ok(());
        };
        let at = if self.is_here {
            &self.here
        } else {
            &self.there
        };
        let conn = Connection::open(&at.db).unwrap();
        let has: Option<i64> = {
            use rusqlite::OptionalExtension;
            conn.query_row(
                "SELECT repo_rev FROM space_writer w JOIN space s ON s.id = w.space
                 WHERE s.uri = ?1 AND w.did = ?2 AND w.removed IS NULL",
                (&self.space, BOB),
                |r| r.get(0),
            )
            .optional()
            .unwrap()
        };
        let want = space_support::number(head.rev);
        if self.struck && has.is_some() {
            return Err(format!("is back\n{}", self.log.join("\n")));
        }
        if self.struck || has == Some(want) {
            return Ok(());
        }
        Err(format!(
            "the host (here: {}) has {has:?} of {} ({want})\n{}",
            self.is_here,
            head.rev,
            self.log.join("\n")
        ))
    }
}

/// Alice's space on its way here, copied and brought in as `move-in` does it
/// right before the directory is told, with what happens in between.
struct Way(World);

impl Way {
    fn new(seed: u64) -> Way {
        Way(World::new(seed, Ways::default()))
    }

    /// The neighbour writes, a second later.
    fn writes(&mut self) {
        self.0.now += SECOND;
        self.0.write();
    }

    /// What is owed is told, and the answers come, a second later.
    fn told(&mut self) {
        self.0.now += SECOND;
        self.0.tell(true);
    }

    fn copied(&mut self) -> Vec<u8> {
        self.0.now += SECOND;
        self.0.say("copied".into());
        let program = self.0.program();
        let since = program.space_copy_since(space(&self.0.space), self.0.now);
        self.0.since = Some(since.unwrap());
        self.0.copied(&self.0.there)
    }

    fn brought(&mut self, copy: &[u8]) {
        self.0.now += SECOND;
        let here = &self.0.here;
        here.store
            .space_meta_import_from(
                &here.alice,
                space(&self.0.space),
                &mut &copy[..],
                CameFrom {
                    server: "https://old.example.com",
                    repo_follows: false,
                    since: self.0.since,
                    listed: None,
                },
                self.0.now,
            )
            .unwrap();
        self.0.say("brought in".into());
    }

    fn active(&mut self) {
        self.0.now += SECOND;
        self.0.is_here = true;
        self.0.program().activate(ALICE, self.0.now).unwrap();
        self.0.say("active here".into());
    }

    fn check(&mut self) {
        if let Err(why) = self.0.check() {
            panic!("{why}");
        }
    }
}

#[test]
fn what_the_old_host_took_after_the_last_copy_is_known_here() {
    let mut way = Way::new(1);
    way.writes();
    way.told();
    // The first run of `move-in`, which asks for a code by mail.
    let copy = way.copied();
    way.brought(&copy);
    way.told();
    // The second, with the code. While the copy is on its way here Bob writes.
    let copy = way.copied();
    way.writes();
    way.brought(&copy);
    // Alice's old server is the host until her account is active here.
    way.told();
    way.active();
    way.check();
}

#[test]
fn word_that_came_to_the_old_host_after_the_last_copy_is_known_here() {
    let mut way = Way::new(2);
    way.writes();
    way.told();
    let copy = way.copied();
    way.brought(&copy);
    way.told();
    // Bob writes, and the last copy is made before the old server hears of it.
    way.writes();
    let copy = way.copied();
    way.brought(&copy);
    way.told();
    way.active();
    way.check();
}

#[test]
fn a_first_write_that_the_old_host_took_after_the_copy_is_known_here() {
    let mut way = Way::new(3);
    // Alice has written in the space herself, so the copy has a revision.
    let there = &way.0.there;
    let bytes = record("com.example.note", "from there", &[]);
    let done = there.store.space_write(
        &there.alice,
        space(&way.0.space),
        &[put("com.example.note/a", &bytes)],
        way.0.now,
    );
    done.unwrap().unwrap();
    let copy = way.copied();
    way.writes();
    way.told();
    way.brought(&copy);
    way.active();
    way.check();
}

#[test]
fn an_answer_that_could_not_be_written_down_is_forgotten_when_the_host_is_here() {
    let mut way = Way::new(4);
    let copy = way.copied();
    way.brought(&copy);
    // Bob writes for the first time, and the word is on its way when the server
    // stops taking writes. So the answer is not written down.
    way.writes();
    way.0.ways.late = true;
    let owed = way.0.here.store.space_owed(usize::MAX).unwrap();
    way.0.power(PowerState::Asleep);
    let Owed::Repo { did, rev, data, .. } = &owed[0] else {
        panic!("{owed:?}");
    };
    let outcome = way.0.hears(&way.0.there, did, *rev, data);
    assert!(matches!(outcome, Outcome::Told));
    let done = way.0.here.store.space_outcome(&owed[0], outcome, way.0.now);
    way.0.say(format!("the answer was taken: {done:?}"));
    way.0.power(PowerState::Awake);
    way.active();
    way.check();
}

/// Whoever the keeper took out of the list of writers is back with their next
/// write, and not because the space has moved.
#[test]
fn a_writer_who_was_taken_out_before_the_move_is_not_let_in_by_it() {
    let mut way = Way::new(5);
    way.writes();
    way.told();
    way.writes();
    way.told();
    let there = &way.0.there;
    let hosted = there.store.hosted_space(space(&way.0.space)).unwrap();
    let bob = Did::new(BOB).unwrap();
    let taken = there
        .store
        .space_writer_remove(&hosted.unwrap(), bob, way.0.now);
    assert!(taken.unwrap().is_some());
    let copy = way.copied();
    way.brought(&copy);
    way.active();
    way.told();
    let conn = Connection::open(&way.0.here.db).unwrap();
    let writers: Vec<String> = conn
        .prepare("SELECT did FROM space_writer WHERE removed IS NULL")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(writers.is_empty(), "{writers:?}\n{}", way.0.log.join("\n"));
}

/// How many of these went wrong, and how the first did.
fn wrong(ways: Ways, seeds: std::ops::Range<u64>) -> (usize, usize, Option<String>) {
    let (mut bad, mut all, mut first) = (0, 0, None);
    for seed in seeds {
        let mut world = World::new(seed, ways);
        'moves: for _ in 0..3 {
            for step in 0..4 {
                world.log.clear();
                if ways.strikes && world.rng.chance(1, 2) {
                    world.strike();
                }
                world.meanwhile();
                match step {
                    0 => world.move_in(),
                    1 | 2 => world.rest(),
                    _ => world.move_out(),
                }
                all += 1;
                if let Err(why) = world.check() {
                    bad += 1;
                    first.get_or_insert_with(|| format!("seed {seed}, step {step}: {why}"));
                    break 'moves;
                }
            }
        }
    }
    (bad, all, first)
}

#[test]
fn a_neighbours_last_write_is_with_the_host_after_a_move() {
    let seeds: u64 = std::env::var("SEEDS").map_or(3, |n| n.parse().unwrap());
    let plain = Ways::default();
    let mut any = false;
    for ways in [
        plain,
        Ways {
            late: true,
            ..plain
        },
        Ways {
            restarts: true,
            ..plain
        },
        Ways {
            fails: true,
            ..plain
        },
        Ways {
            sleeps: true,
            ..plain
        },
        Ways {
            late: true,
            restarts: true,
            fails: true,
            sleeps: true,
            ..plain
        },
        Ways {
            asks: true,
            ..plain
        },
        Ways {
            asks: true,
            late: true,
            restarts: true,
            ..plain
        },
        Ways { gap: true, ..plain },
        Ways {
            strikes: true,
            ..plain
        },
        Ways {
            strikes: true,
            gap: true,
            late: true,
            restarts: true,
            sleeps: true,
            fails: true,
            ..plain
        },
        Ways {
            skew: true,
            ..plain
        },
    ] {
        let (bad, all, first) = wrong(ways, 0..seeds);
        println!("{ways:?}: {bad} of {all} steps went wrong");
        if let Some(first) = first {
            println!("  {first}\n");
            any = true;
        }
    }
    assert!(!any);
}
