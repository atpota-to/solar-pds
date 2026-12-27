//! Review of `Store::number_past` beside everything else that moves the event
//! numbers: a random history of two programs on one store, with a clock that is
//! right, behind, ahead and past the end of what is followed, commits that trim,
//! writes that are closed and opened, copies that are put back, and one of the
//! three rows of `sqlite_sequence` lost now and then.
//!
//! It is held against a plain list. What has to hold: each event is numbered
//! past every number that was given out or asked for in this store, and by the
//! clock where that is later; a number that is refused, or asked for while writes
//! are closed, changes nothing; and a reader at any number hears of all that is
//! left after it, and is told that something is gone exactly when that is so.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use rusqlite::Connection;
use solarpds_drisl::Encoder;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Error, NUMBERS_PAST, PowerState, RecordWrite, Store, WriteError};
use solarpds_testkit::Rng;
use std::path::{Path, PathBuf};

const DID: &str = "did:plc:nnnnnnnnnnnnnnnnnnnnnnnn";
const START: u64 = 1_800_000_000_000_000;
const MINUTE: u64 = 60 * 1_000_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
/// The last number that the clock is followed to.
const FOLLOWED: i64 = (1 << 53) - 1;

fn at(micros: u64) -> i64 {
    i64::try_from(micros).unwrap()
}

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x6e; 32]).unwrap()
}

/// The account's DID document, with the key that this store has.
fn document() -> Vec<u8> {
    let json = format!(
        r##"{{"id":"{DID}","verificationMethod":[{{"id":"#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key().public().to_multikey()
    );
    let mut bytes = Vec::new();
    let value = solarpds_drisl::from_json(json.as_bytes()).unwrap();
    assert!(value.encode(&mut bytes));
    bytes
}

/// What a store at this moment has given out.
#[derive(Clone, Default)]
struct Model {
    /// The numbers of the events that are left.
    left: Vec<i64>,
    /// The newest number that is gone, or 0.
    gone: i64,
    /// The last number that was given out or asked for.
    last: i64,
}

fn left(store: &Store) -> Vec<i64> {
    let events = store.events_after(-1, 1_000_000).unwrap();
    events.into_iter().map(|(seq, _)| seq).collect()
}

struct World {
    rng: Rng,
    path: PathBuf,
    /// A server and a command, say.
    open: [Store; 2],
    model: Model,
    now: u64,
    is_closed: bool,
    posts: u64,
}

fn both(path: &Path) -> [Store; 2] {
    [0, 1].map(|_| Store::open_existing(path).unwrap())
}

impl World {
    fn clock(&mut self) -> u64 {
        self.now += self.rng.below(3 * HOUR);
        match self.rng.below(12) {
            0 => self.now - self.rng.below(10 * DAY),
            1 => self.rng.below(DAY),
            2 => self.now + self.rng.below(400 * DAY),
            _ => self.now,
        }
    }

    /// An event, if writes are open.
    fn write(&mut self) {
        let mut now = self.clock();
        self.posts += 1;
        let store = &self.open[self.rng.index(2)];
        // A revision runs out where the clock is not followed any more.
        let is_commit = self.rng.below(4) != 0;
        if !is_commit && self.rng.below(10) == 0 {
            now = u64::try_from(FOLLOWED).unwrap() + self.rng.below(3);
        }
        let done: Result<(), Error> = if is_commit {
            let mut record = Vec::new();
            Encoder::new(&mut record)
                .map(1)
                .text("$type")
                .text("app.bsky.feed.post");
            let create = RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey: &format!("k{}", self.posts),
                record: &record,
            };
            store
                .write(DID, &[create], now)
                .map(|_| ())
                .map_err(|e| match e {
                    WriteError::Store(e) => e,
                    other => panic!("{other}"),
                })
        } else {
            let handle = format!("h{}.test", self.posts);
            store.set_identity(DID, Some(&handle), &document(), now)
        };
        if self.is_closed {
            assert!(matches!(done, Err(Error::WritesClosed)), "{done:?}");
            return;
        }
        done.unwrap();
        let by_clock = if at(now) <= FOLLOWED { at(now) } else { 0 };
        let number = by_clock.max(self.model.last + 1);
        self.model.last = number;
        self.model.left.push(number);
        // How many go is held elsewhere: here they are the oldest, and are noted.
        let left = left(store);
        let gone = self.model.left.len() - left.len();
        if let Some(newest) = self.model.left.drain(..gone).next_back() {
            assert!(is_commit);
            self.model.gone = newest;
        }
    }

    fn number_past(&mut self) {
        let last = self.model.last;
        let near = at(self.rng.below(5)) - 2;
        let end = *NUMBERS_PAST.end();
        let event = match self.rng.below(12) {
            0 => at(self.rng.below(4)) - 2,
            1 if self.rng.below(12) == 0 => end - at(self.rng.below(2)),
            2 => end + 1 + at(self.rng.below(5)),
            3 => [i64::MIN, i64::MAX, FOLLOWED][self.rng.index(3)],
            4..=6 => last + near,
            7..=9 => at(self.now) + at(self.rng.below(40 * DAY)),
            _ => at(self.now - self.rng.below(40 * DAY)),
        };
        let given = self.open[self.rng.index(2)].number_past(event);
        if self.is_closed {
            assert!(matches!(given, Err(Error::WritesClosed)), "{given:?}");
            return;
        }
        assert_eq!(given.unwrap(), last, "asked for {event}");
        if NUMBERS_PAST.contains(&event) {
            self.model.last = last.max(event);
        }
    }

    /// Both programs say what the list says, at any number.
    fn look(&mut self, what: &str) {
        let model = &self.model;
        for store in &self.open {
            assert_eq!(store.newest_event().unwrap(), model.last, "{what}");
            assert_eq!(left(store), model.left, "{what}");
            for _ in 0..4 {
                let near = match self.rng.below(4) {
                    0 => model.gone,
                    1 => model.last,
                    2 => model.left.first().copied().unwrap_or(0),
                    _ => model.left[self.rng.index(model.left.len())],
                };
                let after = near + at(self.rng.below(3)) - 1;
                let next = store.next_events(after, usize::MAX).unwrap();
                let heard: Vec<i64> = next.events.iter().map(|(seq, _)| *seq).collect();
                let all = model.left.iter().copied().filter(|&seq| seq > after);
                assert_eq!(heard, all.take(64).collect::<Vec<_>>(), "{what}: {after}");
                if !heard.is_empty() {
                    assert_eq!(next.missed, model.gone > after.max(0), "{what}: {after}");
                }
            }
        }
    }
}

/// Holds.
#[test]
fn every_event_is_numbered_past_what_was_given_out_or_asked_for() {
    let (mut raised, mut trimmed, mut lost, mut back) = (0, 0, 0, 0);
    let seeds = std::env::var("REVIEW41_SEEDS").ok();
    for seed in 0..seeds.and_then(|n| n.parse().ok()).unwrap_or(12) {
        let dir = TempDir::new(&format!("review41-past-{seed}"));
        let path = dir.file("s.db");
        let store = Store::open(&path).unwrap();
        store.create_account(DID, &key(), START).unwrap();
        let first = left(&store);
        drop(store);
        let mut world = World {
            rng: Rng::new(0x4100 + seed),
            open: both(&path),
            path,
            model: Model {
                last: *first.last().unwrap(),
                left: first,
                gone: 0,
            },
            now: START,
            is_closed: false,
            posts: 0,
        };
        let mut copies: Vec<(PathBuf, Model, bool)> = Vec::new();
        for step in 0..250 {
            let before = world.model.clone();
            let what = match world.rng.below(40) {
                0..=25 => {
                    world.write();
                    trimmed += usize::from(world.model.gone > before.gone);
                    "a write"
                }
                26..=31 => {
                    world.number_past();
                    raised += usize::from(world.model.last > before.last);
                    "number-past"
                }
                32 | 33 => {
                    world.is_closed = !world.is_closed;
                    let state = if world.is_closed {
                        PowerState::WindingDown
                    } else {
                        PowerState::Awake
                    };
                    world.open[0].set_power(state, None, world.now).unwrap();
                    "the power"
                }
                34 => {
                    let copy = dir.file(&format!("copy{step}.db"));
                    world.open[1].checkpoint().unwrap();
                    std::fs::copy(&world.path, &copy).unwrap();
                    copies.push((copy, world.model.clone(), world.is_closed));
                    "a copy"
                }
                35 if !copies.is_empty() => {
                    let (copy, model, is_closed) = copies[world.rng.index(copies.len())].clone();
                    world.path = dir.file(&format!("s{step}.db"));
                    std::fs::copy(copy, &world.path).unwrap();
                    world.open = both(&world.path);
                    (world.model, world.is_closed) = (model, is_closed);
                    back += 1;
                    "a copy that was put back"
                }
                // As `.recover` leaves a file whose page with them was damaged. What
                // was asked for and never used is lost with it, and what is gone
                // can only be told from the oldest that is left.
                36 => {
                    let gone = world.rng.below(8);
                    let conn = Connection::open(&world.path).unwrap();
                    for (n, name) in ["event", "event_trimmed", "event_kept"].iter().enumerate() {
                        if gone & (1 << n) != 0 {
                            conn.execute("DELETE FROM sqlite_sequence WHERE name = ?1", [name])
                                .unwrap();
                        }
                    }
                    drop(conn);
                    world.open = both(&world.path);
                    let (first, last) = world.open[0].event_range().unwrap().unwrap();
                    if gone & 1 != 0 {
                        world.model.last = last;
                    }
                    if gone & 2 != 0 {
                        world.model.gone = first - 1;
                    }
                    lost += 1;
                    "rows that were lost"
                }
                _ => "nothing",
            };
            world.look(&format!("seed {seed}, step {step}, after {what}"));
        }
        let conn = Connection::open(&world.path).unwrap();
        let kept: i64 = conn
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name = 'event_kept'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kept, at(world.model.left.len() as u64));
    }
    assert!(
        raised > 20 && trimmed > 50 && lost > 20 && back > 20,
        "{raised} {trimmed} {lost} {back}"
    );
}
