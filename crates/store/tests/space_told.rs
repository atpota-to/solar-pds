//! What the hosts of spaces have heard: what is owed, what is remembered and
//! what is written down.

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
use solarpds_store::space::{Outcome, Owed, SpaceCommitted};
use solarpds_store::{Account, PowerState, Store};
use space_support::{ALICE, BOB, FAR, START, account, number, put, record, space, uri};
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
fn the_first_answer_is_written_at_once_and_later_ones_with_the_next_write() {
    let w = world("told-memory");
    let one = w.write("one");
    w.outcome(&w.owed().unwrap(), Outcome::Told, START);
    assert_eq!(w.owed(), None);
    assert_eq!(w.row().0, Some(number(one.rev)));

    // From here on an answer costs the disk nothing.
    let two = w.write("two");
    let pages_before: i64 = w
        .conn
        .query_row("PRAGMA data_version", [], |r| r.get(0))
        .unwrap();
    w.outcome(&w.owed().unwrap(), Outcome::Told, START);
    assert_eq!(w.owed(), None);
    assert_eq!(w.row().0, Some(number(one.rev)));
    let pages_after: i64 = w
        .conn
        .query_row("PRAGMA data_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(pages_before, pages_after, "nothing was committed");

    // Another process does not know yet, and would tell it once more.
    let other = Store::open_existing(&w.db).unwrap();
    assert_eq!(other.space_owed(10).unwrap().len(), 1);
    drop(other);

    // The next write takes it along, and is itself owed.
    let three = w.write("three");
    assert_eq!(w.row().0, Some(number(two.rev)));
    match w.owed() {
        Some(Owed::Repo { rev, .. }) => assert_eq!(rev, three.rev),
        other => panic!("{other:?}"),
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
fn what_is_remembered_does_not_count_once_the_row_says_otherwise() {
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

#[test]
fn while_writes_are_closed_an_answer_is_remembered_and_a_failure_is_not() {
    let w = world("told-closed");
    w.write("one");
    let owed = w.owed().unwrap();
    w.store
        .set_power(PowerState::WindingDown, None, START)
        .unwrap();
    assert_eq!(w.owed(), None);
    w.outcome(&owed, Outcome::Again, START);
    assert_eq!(w.row(), (None, None, 0));
    w.store.set_power(PowerState::Awake, None, START).unwrap();
    assert_eq!(w.owed(), Some(owed.clone()));

    w.store
        .set_power(PowerState::WindingDown, None, START)
        .unwrap();
    w.outcome(&owed, Outcome::Told, START);
    w.store.set_power(PowerState::Awake, None, START).unwrap();
    assert_eq!(w.owed(), None);
}

/// A host whose word cannot be written down is not told for ever.
#[test]
fn a_store_that_cannot_be_written_does_not_make_the_same_notice_go_again() {
    let w = world("told-locked");
    w.write("one");
    let owed = w.owed().unwrap();
    // Somebody holds the write lock for longer than anybody waits.
    w.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(w.store.space_outcome(&owed, Outcome::Told, START).is_err());
    w.conn.execute_batch("ROLLBACK").unwrap();
    assert_eq!(w.owed(), None);
    assert_eq!(w.row().0, None);
}

#[test]
fn more_answers_than_are_remembered_are_written_down_together() {
    let w = world("told-many");
    let bytes = record("com.example.note", "n", &[]);
    let bob = account(&w.store, BOB, true);
    let mut spaces = Vec::new();
    for n in 0..64 {
        spaces.push(uri(FAR, &format!("s{n}")));
    }
    let write = |uri: &str| {
        w.store
            .space_write(
                &bob,
                space(uri),
                &[put("com.example.note/a", &bytes)],
                START,
            )
            .unwrap()
            .unwrap()
    };
    let told = || -> i64 {
        w.conn
            .query_row(
                "SELECT count(*) FROM space_repo WHERE told = rev",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    // Every host answers once, so that all later answers are remembered.
    for uri in &spaces {
        write(uri);
        let owed = w.store.space_owed(1).unwrap();
        w.outcome(&owed[0], Outcome::Told, START);
    }
    assert_eq!(told(), 64);
    for uri in &spaces {
        write(uri);
    }
    assert_eq!(told(), 0);
    let owed = w.store.space_owed(100).unwrap();
    assert_eq!(owed.len(), 64);
    for owed in &owed[..63] {
        w.outcome(owed, Outcome::Told, START);
    }
    assert_eq!(told(), 0);
    assert_eq!(w.store.space_owed(10).unwrap().len(), 1);
    w.outcome(&owed[63], Outcome::Told, START);
    assert_eq!(told(), 64);
    assert_eq!(w.owed(), None);
}

/// Once all has been said after a start, a server has what it remembers written
/// down, so that the next start does not say it again.
#[test]
fn what_is_remembered_is_written_down_when_that_is_asked_for() {
    let w = world("told-write");
    let version = || -> i64 {
        w.conn
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .unwrap()
    };
    w.store.space_write_told().unwrap();
    let one = w.write("one");
    w.outcome(&w.owed().unwrap(), Outcome::Told, START);
    // With nothing remembered nothing is written, not even an empty commit.
    let before = version();
    w.store.space_write_told().unwrap();
    assert_eq!(version(), before);

    let two = w.write("two");
    w.outcome(&w.owed().unwrap(), Outcome::Told, START);
    assert_eq!(w.row().0, Some(number(one.rev)));
    // Not while writes are closed, and that is no error: it stays remembered.
    let power = |state| w.store.set_power(state, None, START).unwrap();
    power(PowerState::Asleep);
    w.store.space_write_told().unwrap();
    power(PowerState::Awake);
    assert_eq!(w.row().0, Some(number(one.rev)));
    assert_eq!(w.owed(), None);
    w.store.space_write_told().unwrap();
    assert_eq!(w.row(), (Some(number(two.rev)), None, 0));
    assert_eq!(w.owed(), None);

    // Whatever was written meanwhile is not taken for heard.
    let three = w.write("three");
    w.outcome(&w.owed().unwrap(), Outcome::Told, START);
    w.conn
        .execute("UPDATE space_repo SET told = NULL", [])
        .unwrap();
    w.store.space_write_told().unwrap();
    assert_eq!(w.row().0, None);
    match w.owed() {
        Some(Owed::Repo { rev, .. }) => assert_eq!(rev, three.rev),
        other => panic!("{other:?}"),
    }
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
    // What has been taken is not owed, whether that is on disk yet or not.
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
