//! What the hosts of spaces have heard: what is owed, and what is written down of
//! their answers.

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
use solarpds_store::space::{Outcome, Owed, SpaceCommitted, SpaceHead, Word};
use solarpds_store::{Account, PowerState, Store};
use space_support::{ALICE, FAR, START, account, number, put, record, space, uri};
use std::path::PathBuf;

const DAY: u64 = 24 * 60 * 60 * 1_000_000;

struct World {
    _dir: TempDir,
    db: PathBuf,
    store: Store,
    alice: Account,
    far: String,
    conn: Connection,
}

fn world(name: &str) -> World {
    let dir = TempDir::new(name);
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let conn = Connection::open(&db).unwrap();
    World {
        db,
        store,
        alice,
        far: uri(FAR, "one"),
        conn,
        _dir: dir,
    }
}

impl World {
    fn write(&self, text: &str) -> SpaceCommitted {
        let bytes = record("com.example.note", text, &[]);
        self.store
            .space_write(
                &self.alice,
                space(&self.far),
                &[put("com.example.note/a", &bytes)],
                START,
            )
            .unwrap()
            .unwrap()
    }

    /// `told`, `owed_since` and `tries` of the only repo.
    fn row(&self) -> (Option<i64>, Option<i64>, i64) {
        self.conn
            .query_row("SELECT told, owed_since, tries FROM space_repo", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap()
    }

    fn head(&self) -> SpaceHead {
        let head = self.store.space_head(&self.alice, space(&self.far));
        head.unwrap().unwrap()
    }

    fn owed(&self) -> Option<Owed> {
        let mut owed = self.store.space_owed(10).unwrap();
        assert!(owed.len() <= 1, "{owed:?}");
        owed.pop()
    }

    fn outcome(&self, owed: &Owed, outcome: Outcome, now: u64) {
        self.store.space_outcome(owed, outcome, now).unwrap();
    }
}

#[test]
fn what_is_owed_is_the_newest_head_and_is_on_disk_with_it() {
    let w = world("told-owed");
    w.write("one");
    let done = w.write("two");
    assert!(!done.told);
    let expected = Owed::Repo {
        repo: done.repo,
        space: w.far.clone(),
        did: ALICE.to_owned(),
        rev: done.rev,
        data: done.data,
        owed_since: None,
        tries: 0,
    };
    assert_eq!(w.owed(), Some(expected.clone()));
    // Another process, or this one after a restart, finds the same.
    let other = Store::open_existing(&w.db).unwrap();
    assert_eq!(other.space_owed(10).unwrap(), [expected]);
}

#[test]
fn every_answer_is_there_for_every_process_at_once() {
    let w = world("told-at-once");
    let other = Store::open_existing(&w.db).unwrap();
    let mut heard = None;
    for text in ["one", "two", "three"] {
        let done = w.write(text);
        // The write leaves what the host has heard as it was.
        assert_eq!(w.row().0, heard);
        assert_eq!(other.space_owed(10).unwrap().len(), 1);
        w.outcome(&w.owed().unwrap(), Outcome::Told, START);
        heard = Some(number(done.rev));
        assert_eq!(w.row(), (heard, None, 0));
        assert_eq!((w.owed(), other.space_owed(10).unwrap()), (None, vec![]));
        assert_eq!(other.space_word(&w.head()).unwrap(), Word::Settled);
    }
}

/// A notice that was on its way while the repo was written to again.
#[test]
fn an_answer_about_an_older_head_leaves_the_newer_one_owed() {
    let w = world("told-older");
    w.write("one");
    let old = w.owed().unwrap();
    let two = w.write("two");
    let newer = w.owed().unwrap();
    w.outcome(&old, Outcome::Told, START);
    assert_eq!(w.owed(), Some(newer.clone()));
    w.outcome(&newer, Outcome::Told, START);
    assert_eq!(w.owed(), None);
    // And late word of the older one, whatever it is, changes nothing.
    w.outcome(&old, Outcome::Again, START);
    w.outcome(&old, Outcome::Told, START);
    assert_eq!(w.owed(), None);
    let three = w.write("three");
    assert_eq!(w.row().0, Some(number(two.rev)));
    assert!(three.rev > two.rev);
}

/// As when a space moves to another server: its new host has heard nothing.
#[test]
fn what_the_row_says_is_all_there_is_to_go_by() {
    let w = world("told-moved");
    w.write("one");
    w.outcome(&w.owed().unwrap(), Outcome::Told, START);
    w.write("two");
    w.outcome(&w.owed().unwrap(), Outcome::Told, START);
    assert_eq!(w.owed(), None);
    w.conn
        .execute("UPDATE space_repo SET told = NULL", [])
        .unwrap();
    assert!(w.owed().is_some());
    w.write("three");
    assert_eq!(w.row().0, None);
    assert!(w.owed().is_some());
}

#[test]
fn failures_are_counted_from_the_first_and_an_answer_ends_them() {
    let w = world("told-failing");
    w.write("one");
    for n in 0..3u64 {
        w.outcome(&w.owed().unwrap(), Outcome::Again, START + n * DAY);
        assert_eq!(
            w.row(),
            (
                None,
                Some(i64::try_from(START).unwrap()),
                i64::try_from(n).unwrap() + 1
            )
        );
    }
    match w.owed() {
        Some(Owed::Repo {
            owed_since, tries, ..
        }) => assert_eq!((owed_since, tries), (Some(START), 3)),
        other => panic!("{other:?}"),
    }
    // A write does not start the count again.
    let two = w.write("two");
    assert_eq!(w.row().1, Some(i64::try_from(START).unwrap()));
    w.outcome(&w.owed().unwrap(), Outcome::Told, START + 4 * DAY);
    assert_eq!(w.row(), (Some(number(two.rev)), None, 0));
}

#[test]
fn a_host_is_given_up_on_after_a_week_and_tried_once_with_each_write_after() {
    let w = world("told-given-up");
    w.write("one");
    // Many failures in a short time are not enough, and neither is a week with
    // few.
    for n in 0..12 {
        w.outcome(&w.owed().unwrap(), Outcome::Again, START + n);
    }
    assert!(w.owed().is_some());
    w.outcome(&w.owed().unwrap(), Outcome::Again, START + 7 * DAY);
    assert_eq!(w.owed(), None);
    w.write("two");
    let once = w.owed().unwrap();
    w.outcome(&once, Outcome::Again, START + 7 * DAY + 1);
    assert_eq!(w.owed(), None);

    // Or at once, when whoever tries says so.
    let w = world("told-given-up-now");
    w.write("one");
    w.outcome(&w.owed().unwrap(), Outcome::GivenUp, START);
    assert_eq!(w.owed(), None);
    let two = w.write("two");
    w.outcome(&w.owed().unwrap(), Outcome::Told, START);
    assert_eq!(w.row(), (Some(number(two.rev)), None, 0));

    let w = world("told-few-tries");
    w.write("one");
    w.outcome(&w.owed().unwrap(), Outcome::Again, START);
    for n in 1..7 {
        w.outcome(&w.owed().unwrap(), Outcome::Again, START + 30 * DAY + n);
    }
    assert!(w.owed().is_some());
    w.outcome(&w.owed().unwrap(), Outcome::Again, START + 30 * DAY + 7);
    assert_eq!(w.owed(), None);
}

/// After a week without power the first tries may fail for want of the server's own
/// way out. They count, and the host is given up on only by one that comes later.
#[test]
fn nobody_is_given_up_on_for_a_failure_right_after_a_start() {
    let w = world("told-too-soon");
    w.write("one");
    for n in 0..12 {
        w.outcome(&w.owed().unwrap(), Outcome::Again, START + n);
    }
    for n in 0..5 {
        w.outcome(&w.owed().unwrap(), Outcome::TooSoon, START + 8 * DAY + n);
    }
    assert_eq!(w.row(), (None, Some(i64::try_from(START).unwrap()), 17));
    w.outcome(&w.owed().unwrap(), Outcome::Again, START + 8 * DAY + 5);
    assert_eq!(w.owed(), None);
    // What is written after that is tried until one that comes later, too.
    w.write("two");
    for n in 0..12 {
        w.outcome(&w.owed().unwrap(), Outcome::TooSoon, START + 9 * DAY + n);
    }
    let owed = w.owed().unwrap();
    w.outcome(&owed, Outcome::Again, START + 10 * DAY);
    assert_eq!(w.owed(), None);
    // The first failure of all can be one of these.
    let w = world("told-too-soon-first");
    w.write("one");
    w.outcome(&w.owed().unwrap(), Outcome::TooSoon, START);
    assert_eq!(w.row(), (None, Some(i64::try_from(START).unwrap()), 1));
}

/// Whoever had an answer just as the server went to sleep is told once more after
/// it: that is all it costs.
#[test]
fn nothing_is_written_down_while_writes_are_closed() {
    let w = world("told-closed");
    w.write("one");
    let owed = w.owed().unwrap();
    for state in [
        PowerState::WindingDown,
        PowerState::Asleep,
        PowerState::Waking,
    ] {
        w.store.set_power(state, None, START).unwrap();
        assert_eq!(w.owed(), None);
        for outcome in [Outcome::Told, Outcome::Again, Outcome::GivenUp] {
            w.outcome(&owed, outcome, START);
        }
        assert_eq!(w.row(), (None, None, 0));
    }
    w.store.set_power(PowerState::Awake, None, START).unwrap();
    assert_eq!(w.owed(), Some(owed.clone()));
    w.outcome(&owed, Outcome::Told, START);
    assert_eq!(w.owed(), None);
}

/// Whoever tells is told so, or would tell the same for ever.
#[test]
fn an_answer_that_cannot_be_written_down_is_an_error_and_is_owed_still() {
    let w = world("told-locked");
    let done = w.write("one");
    let owed = w.owed().unwrap();
    // Somebody holds the write lock for longer than anybody waits.
    w.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(w.store.space_outcome(&owed, Outcome::Told, START).is_err());
    w.conn.execute_batch("ROLLBACK").unwrap();
    assert_eq!(w.owed(), Some(owed.clone()));
    assert_eq!(w.row(), (None, None, 0));
    w.outcome(&owed, Outcome::Told, START);
    assert_eq!((w.owed(), w.row().0), (None, Some(number(done.rev))));
}

/// Between finding what is owed and saying it anything can happen, and so it
/// is asked for once more by its number.
#[test]
fn what_is_owed_is_found_again_as_it_stands_by_then() {
    let w = world("told-still");
    let first = w.write("one");
    let found = w.owed().unwrap();
    let still = || w.store.space_still_owed(&found).unwrap();
    assert_eq!(still(), Some(found.clone()));
    // Another repo is another.
    let other = uri(FAR, "two");
    let bytes = record("com.example.note", "else", &[]);
    w.store
        .space_write(
            &w.alice,
            space(&other),
            &[put("com.example.note/a", &bytes)],
            START,
        )
        .unwrap();
    assert_eq!(still(), Some(found.clone()));
    // It is told as it is now.
    let second = w.write("two");
    let Some(Owed::Repo { repo, rev, .. }) = still() else {
        panic!("it is not owed");
    };
    assert_eq!((repo, rev), (first.repo, second.rev));
    // Nothing is said while that is not to be, nor for somebody who has gone.
    w.store
        .set_power(PowerState::WindingDown, None, START)
        .unwrap();
    assert_eq!(still(), None);
    w.store.set_power(PowerState::Awake, None, START).unwrap();
    w.store.deactivate(ALICE, START).unwrap();
    assert_eq!(still(), None);
    w.store.activate(ALICE, START).unwrap();
    let now = still().unwrap();
    // What has been taken is not owed.
    w.outcome(&now, Outcome::Told, START);
    assert_eq!(still(), None);
    w.write("three");
    let now = still().unwrap();
    w.outcome(&now, Outcome::Told, START);
    assert_eq!(still(), None);
    // The other still is.
    assert_eq!(w.store.space_owed(10).unwrap().len(), 1);
    // A store with nothing in it owes nothing.
    let empty = world("told-still-empty");
    assert_eq!(empty.store.space_still_owed(&found).unwrap(), None);
}
