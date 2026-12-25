//! The firehose's log is bounded by its bytes too: an app that is let write
//! makes events of up to two megabytes, and as many of them as the log keeps
//! would be more than a card holds.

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
use solarpds_store::{MAX_LOG_BYTES, RecordWrite, Store};
use solarpds_testkit::Rng;

const DID: &str = "did:plc:nnnnnnnnnnnnnnnnnnnnnnnn";
const START: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 60 * 60 * 1_000_000;

fn made(dir: &TempDir) -> (Store, Connection) {
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4e; 32]).unwrap();
    store.create_account(DID, &key, START).unwrap();
    let conn = Connection::open(dir.file("s.db")).unwrap();
    // The test's own writes need no power cut.
    conn.pragma_update(None, "synchronous", "OFF").unwrap();
    (store, conn)
}

/// A commit with a record of about this many bytes, in the place of the one before.
fn post(store: &Store, bytes: usize, now: u64) {
    let text = "x".repeat(bytes);
    let mut record = Vec::new();
    Encoder::new(&mut record)
        .map(3)
        .text("n")
        .int(i64::try_from(now).unwrap())
        .text("text")
        .text(&text)
        .text("$type")
        .text("com.example.a");
    let (collection, rkey) = ("com.example.a", "self");
    let write = if store.counts().unwrap().1 == 0 {
        RecordWrite::Create {
            collection,
            rkey,
            record: &record,
        }
    } else {
        RecordWrite::Update {
            collection,
            rkey,
            record: &record,
        }
    };
    store.write(DID, &[write], now).unwrap();
}

/// How many events there are, and how many bytes they have, by counting.
fn counted(conn: &Connection) -> (i64, i64) {
    conn.query_row(
        "SELECT count(*), coalesce(sum(length(frame)), 0) FROM event",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .unwrap()
}

/// How many bytes the store has written down.
fn noted(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT seq FROM sqlite_sequence WHERE name = 'event_bytes'",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

/// Puts events of this size into the log, as young as the account.
fn fill(conn: &mut Connection, events: i64, bytes: i64) {
    let tx = conn.transaction().unwrap();
    for n in 0..events {
        tx.execute(
            "INSERT INTO event (seq, account, time, frame) VALUES (?1, 1, ?2, zeroblob(?3))",
            [START as i64 + 1_000 + n, START as i64, bytes],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

/// A log of large events from the last hour: neither their number nor their age
/// is a reason for any to go. The next commits take the oldest out until it is
/// within its bytes, and the newest stay.
#[test]
fn a_log_of_large_events_is_trimmed_by_its_bytes() {
    let dir = TempDir::new("bytes-large");
    let (store, mut conn) = made(&dir);
    let events = MAX_LOG_BYTES / 2_000_000 + 4;
    fill(&mut conn, events, 2_000_000);
    assert!(counted(&conn).1 > MAX_LOG_BYTES);
    let newest = store.newest_event().unwrap();
    for n in 1..=5 {
        post(&store, 100, START + HOUR + n);
    }
    let (left, bytes) = counted(&conn);
    assert!(bytes <= MAX_LOG_BYTES, "{bytes} in {left} events");
    // No more than it takes.
    assert!(bytes > MAX_LOG_BYTES - 2_100_000, "{bytes}");
    assert_eq!(noted(&conn), bytes);
    assert!(store.next_events(newest - 1, 1).unwrap().events[0].0 == newest);
    // Whoever has read none of those that went is told that it missed some.
    assert!(store.next_events(START as i64 + 1, 1).unwrap().missed);
}

/// The log is full of small events when large ones begin to come: it does not
/// grow while the small ones go. What one commit takes out stays bounded.
#[test]
fn small_events_make_room_for_a_large_one_at_once() {
    let dir = TempDir::new("bytes-small");
    let (store, mut conn) = made(&dir);
    fill(&mut conn, 3_000, 4_000);
    // As if there were many more in front of them.
    let full = MAX_LOG_BYTES;
    conn.execute(
        "UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'event_bytes'",
        [full],
    )
    .unwrap();
    for n in 1..=4 {
        let before = counted(&conn).0;
        post(&store, 950_000, START + HOUR + n);
        assert!(noted(&conn) <= full, "{}", noted(&conn) - full);
        let gone = before + 1 - counted(&conn).0;
        assert!((1..=1_024).contains(&gone), "{gone}");
    }
    // Far over, as a log from before there was a bound can be: bit by bit.
    conn.execute(
        "UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'event_bytes'",
        [4 * full],
    )
    .unwrap();
    let before = counted(&conn).0;
    post(&store, 100, START + 2 * HOUR);
    let gone = before + 1 - counted(&conn).0;
    assert!((900..=1_024).contains(&gone), "{gone}");
}

/// The bytes that are written down are those there are, whatever is written,
/// trimmed or deleted; and are worked out again if they are missing.
#[test]
fn the_bytes_that_are_noted_are_those_there_are() {
    let dir = TempDir::new("bytes-noted");
    let (store, conn) = made(&dir);
    assert_eq!(noted(&conn), counted(&conn).1);
    let mut rng = Rng::new(7);
    let mut now = START;
    for _ in 0..200 {
        now += rng.below(6) * HOUR;
        let bytes = usize::try_from(rng.below(20_000)).unwrap();
        post(&store, bytes, now);
        assert_eq!(noted(&conn), counted(&conn).1);
    }
    let there = counted(&conn).1;
    drop(store);
    // An older program that still has the store open puts an event in empty and
    // fills it after.
    conn.execute_batch(
        "INSERT INTO event (account, time, frame) VALUES (1, 1800000000000000, x'');
         UPDATE event SET frame = x'000102' WHERE seq = last_insert_rowid();",
    )
    .unwrap();
    assert_eq!(noted(&conn), there + 3);
    conn.execute("DELETE FROM sqlite_sequence WHERE name = 'event_bytes'", [])
        .unwrap();
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    assert_eq!(noted(&conn), there + 3);
    drop(store);
    // And for a store from before they were kept.
    old_versions::back_to(&conn, 13);
    drop(Store::open_existing(&dir.file("s.db")).unwrap());
    assert_eq!(noted(&conn), there + 3);
}
