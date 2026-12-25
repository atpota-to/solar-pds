//! Review of the two notes about the event log that live in SQLite's own table
//! `sqlite_sequence`: how many events there are, and the newest that was
//! trimmed.
//!
//! They come through whatever an owner may do to the file with the tools there
//! are: VACUUM, a copy by VACUUM INTO, a dump, a delete of everything, a delete
//! from another database this one is attached to, and an upgrade from every
//! older version, also with several programs at once.
//!
//! What went wrong is in the last two tests: once the rows of that table were
//! lost, as after `.recover` of a file whose page with it was damaged, nothing
//! made them again. The triggers only update a row that is there and `noted`
//! takes one that is not for 0, so from then on, for as long as the store was
//! used, no reader was told that it missed something and the log was no longer
//! bounded by its count. Nothing said so either: `quick_check` finds nothing.
//! And with the clock behind, an event got a number below those there are,
//! where SQLite, which gave the numbers before, also looked at the largest in
//! the table: no reader ever heard of it. Opening the store makes them again now.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod old_versions;

use common::TempDir;
use rusqlite::Connection;
use solarpds_drisl::Encoder;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{RecordWrite, Store};
use solarpds_testkit::Rng;
use std::path::Path;

const DID: &str = "did:plc:kkkkkkkkkkkkkkkkkkkkkkkk";
const START: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 60 * 60 * 1_000_000;
const DAY: u64 = 24 * HOUR;

fn at(micros: u64) -> i64 {
    i64::try_from(micros).unwrap()
}

/// A store with one account, made at `START`.
fn made(path: &Path) -> Store {
    let store = Store::open(path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x6b; 32]).unwrap();
    store.create_account(DID, &key, START).unwrap();
    store
}

fn post(store: &Store, now: u64) -> i64 {
    let mut record = Vec::new();
    Encoder::new(&mut record)
        .map(1)
        .text("$type")
        .text("app.bsky.feed.post");
    let rkey = format!("k{}", store.counts().unwrap().1);
    let create = RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: &rkey,
        record: &record,
    };
    store.write(DID, &[create], now).unwrap().seq.unwrap()
}

/// The numbers of the events there are, and two of the notes: how many, and the
/// newest that is gone.
fn log(conn: &Connection) -> (Vec<i64>, Vec<i64>, Vec<i64>) {
    let list = |sql: &str| -> Vec<i64> {
        conn.prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    (
        list("SELECT seq FROM event ORDER BY seq"),
        list("SELECT seq FROM sqlite_sequence WHERE name = 'event_kept'"),
        list("SELECT seq FROM sqlite_sequence WHERE name = 'event_trimmed'"),
    )
}

/// The notes say what is there, and there is one of each.
fn is_right(conn: &Connection, trimmed: i64, what: &str) {
    let (events, kept, gone) = log(conn);
    assert_eq!(kept, [at(events.len() as u64)], "{what}");
    assert_eq!(gone, [trimmed], "{what}");
    let bytes: (i64, i64) = conn
        .query_row(
            "SELECT (SELECT seq FROM sqlite_sequence WHERE name = 'event_bytes'),
                (SELECT coalesce(sum(length(frame)), 0) FROM event)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(bytes.0, bytes.1, "{what}");
}

/// Holds. From every version there was, with several programs opening the store
/// at the same moment.
#[test]
fn every_older_version_gets_its_notes_once() {
    for version in 1..=12 {
        let dir = TempDir::new(&format!("review40-from-{version}"));
        let path = dir.file("s.db");
        let store = made(&path);
        for n in 1..=4 {
            post(&store, START + n * HOUR);
        }
        drop(store);
        let conn = Connection::open(&path).unwrap();
        old_versions::back_to(&conn, version);
        let mut trimmed = 0;
        if version >= 4 {
            // Numbers as they were, the first five gone.
            conn.execute_batch(
                "DELETE FROM event; UPDATE sqlite_sequence SET seq = 0 WHERE name = 'event';",
            )
            .unwrap();
            for n in 0..9 {
                conn.execute(
                    "INSERT INTO event (account, time, frame) VALUES (1, ?1, x'00')",
                    [at(START) + n],
                )
                .unwrap();
            }
            conn.execute("DELETE FROM event WHERE seq <= 5", [])
                .unwrap();
            trimmed = 5;
        }
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| Store::open_existing(&path).unwrap().newest_event().unwrap());
            }
        });
        is_right(&conn, trimmed, &format!("from version {version}"));
        let store = Store::open_existing(&path).unwrap();
        assert_eq!(
            store.newest_event().unwrap(),
            if version >= 4 { 9 } else { 0 }
        );
        if version < 4 {
            // Its key was not kept then, so nothing can be written to it.
            continue;
        }
        let now = START + DAY;
        assert_eq!(post(&store, now), at(now), "from version {version}");
        is_right(
            &conn,
            trimmed,
            &format!("from version {version}, and a post"),
        );
        assert!(store.next_events(4, 1).unwrap().missed);
        assert!(!store.next_events(5, 1).unwrap().missed);
    }
}

/// What `sqlite3 store.db .dump` prints, in the order it prints it: tables and
/// rows, then the numbers of `sqlite_sequence`, then indexes and triggers.
fn dumped(from: &Connection, to: &Path) {
    let into = Connection::open(to).unwrap();
    let schema = |tables: bool| -> Vec<(String, String)> {
        let sql = "SELECT name, sql FROM sqlite_schema
                   WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND (type = 'table') = ?1
                   ORDER BY rowid";
        let mut stmt = from.prepare(sql).unwrap();
        stmt.query_map([tables], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let copy = |table: &str| {
        let mut stmt = from.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let marks = vec!["?"; columns].join(", ");
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let values: Vec<rusqlite::types::Value> =
                (0..columns).map(|i| row.get(i).unwrap()).collect();
            into.execute(
                &format!("INSERT INTO {table} VALUES ({marks})"),
                rusqlite::params_from_iter(values),
            )
            .unwrap();
        }
    };
    for (table, sql) in schema(true) {
        into.execute_batch(&sql).unwrap();
        copy(&table);
    }
    into.execute_batch("DELETE FROM sqlite_sequence").unwrap();
    copy("sqlite_sequence");
    for (_, sql) in schema(false) {
        into.execute_batch(&sql).unwrap();
    }
    for pragma in ["application_id", "user_version"] {
        let value: i64 = from
            .query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
            .unwrap();
        into.pragma_update(None, pragma, value).unwrap();
    }
}

/// Holds. A store goes on for a while, is copied or put in order in one of the
/// ways there are, and goes on from the copy.
#[test]
fn the_notes_come_through_what_is_done_to_the_file() {
    let dir = TempDir::new("review40-copies");
    let mut rng = Rng::new(0x40);
    let mut path = dir.file("s0.db");
    let mut store = made(&path);
    let mut now = START;
    let mut trimmed = 0;
    for round in 0..40 {
        for _ in 0..1 + rng.below(12) {
            now += rng.below(DAY);
            let conn = Connection::open(&path).unwrap();
            let before = log(&conn).0;
            post(&store, now);
            let after = log(&conn).0;
            trimmed = before
                .into_iter()
                .filter(|seq| !after.contains(seq))
                .max()
                .unwrap_or(trimmed);
        }
        drop(store);
        let conn = Connection::open(&path).unwrap();
        is_right(&conn, trimmed, "after some posts");
        let next = dir.file(&format!("s{}.db", round + 1));
        let way = round % 5;
        match way {
            0 => conn.execute_batch("VACUUM").unwrap(),
            1 => {
                conn.execute("VACUUM INTO ?1", [next.to_str().unwrap()])
                    .unwrap();
                path = next;
            }
            2 => {
                dumped(&conn, &next);
                path = next;
            }
            3 => {
                // Everything at once, which without a trigger SQLite does
                // without looking at a single row.
                let last = store_last(&conn);
                conn.execute_batch("DELETE FROM event").unwrap();
                trimmed = last;
            }
            _ => {
                // From a database with notes of its own by these names.
                let other = Connection::open_in_memory().unwrap();
                other
                    .execute_batch(
                        "CREATE TABLE event (seq INTEGER PRIMARY KEY AUTOINCREMENT);
                         INSERT INTO sqlite_sequence VALUES ('event_kept', 7), ('event_trimmed', 7);",
                    )
                    .unwrap();
                other
                    .execute("ATTACH ?1 AS store", [path.to_str().unwrap()])
                    .unwrap();
                other
                    .execute_batch(
                        "DELETE FROM store.event
                         WHERE seq = (SELECT min(seq) FROM store.event);",
                    )
                    .unwrap();
                trimmed = {
                    let now: i64 = conn
                        .query_row(
                            "SELECT seq FROM sqlite_sequence WHERE name = 'event_trimmed'",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert!(now > trimmed);
                    now
                };
                let own: Vec<i64> = log(&other).1;
                assert_eq!(own, [7]);
            }
        }
        private(&path);
        let conn = Connection::open(&path).unwrap();
        is_right(&conn, trimmed, &format!("way {way}"));
        store = Store::open_existing(&path).unwrap();
        // A number is never given again, also with nothing left.
        assert!(post(&store, 0) > trimmed);
    }
}

/// As a copy has to be before keys are used from it.
fn private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

fn store_last(conn: &Connection) -> i64 {
    conn.query_row("SELECT max(seq) FROM event", [], |row| row.get(0))
        .unwrap()
}

/// A store that lost the notes was opened, written to and passed as whole
/// without them. Both are worked out again where they are missing, as they are
/// for an older version: how many events there are, and the number before the
/// oldest, or the last one if there is none.
#[test]
fn notes_that_were_lost_are_made_again() {
    let dir = TempDir::new("review40-lost");
    let path = dir.file("s.db");
    let store = made(&path);
    for n in 1..=6 {
        post(&store, START + n * HOUR);
    }
    // Four days on, all of that is trimmed.
    let read = store.events_after(0, 1).unwrap()[0].0;
    post(&store, START + 4 * DAY);
    assert!(store.next_events(read, 1).unwrap().missed);
    drop(store);

    // What `.recover` leaves of a file whose page with this table was damaged:
    // every other row, and none of these.
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("DELETE FROM sqlite_sequence").unwrap();

    let store = Store::open_existing(&path).unwrap();
    assert_eq!(store.quick_check().unwrap(), None);
    post(&store, START + 4 * DAY + HOUR);
    let (events, kept, _) = log(&conn);
    assert_eq!(
        kept,
        [at(events.len() as u64)],
        "how many events there are is not known any more, so nothing bounds the log"
    );
    assert!(
        store.next_events(read, 1).unwrap().missed,
        "a reader is not told that six events are gone"
    );
}

/// The last number given is only looked for in `sqlite_sequence`, so that has to
/// go by the events there are if it was lost.
#[test]
fn a_number_is_past_every_event_there_is() {
    let dir = TempDir::new("review40-back");
    let path = dir.file("s.db");
    let store = made(&path);
    let last = post(&store, START + HOUR);
    drop(store);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("DELETE FROM sqlite_sequence").unwrap();

    let store = Store::open_existing(&path).unwrap();
    // A board that has not been told the time.
    let next = post(&store, 0);
    assert!(next > last, "{next} was given out after {last}");
    assert_eq!(store.next_events(last, 1).unwrap().events.len(), 1);
}
