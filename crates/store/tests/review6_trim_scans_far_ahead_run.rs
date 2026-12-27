//! Review of 31de3cc: with a run of events stamped far ahead at the front
//! of the log, every commit reads the whole run.
//!
//! `trim_events` (crates/store/src/write.rs) looks for "the first event
//! after the run, wherever it is" with
//! `SELECT seq, time FROM event WHERE seq > ?1 AND time <= ?2 ORDER BY seq
//! LIMIT 1`. There is no index on `time`, so SQLite walks the table in
//! `seq` order from the run's start until it finds one, reading every row of
//! the run (and the leaf pages that hold the start of each frame). The run
//! is the whole log when the clock is behind now by more than three days
//! (a board with no RTC that has lost its time, a VM restored with an old
//! clock): every real event is "far ahead", and the first event after them
//! is the one this commit just appended. That lasts until the clock has run
//! three days on its own. It is also the whole log after a clock that was
//! ahead for a while is put right, for three days. Before this commit
//! trimming read the first 65 rows a commit; now it reads up to
//! `MAX_EVENTS_KEPT` (20,000), inside the write transaction.
//!
//! The test fills the log with 20,000 ordinary-sized events, once stamped a
//! day back and once a year ahead, and times the same commits on each. It goes
//! by the quickest commit on each: whatever else the machine is doing makes
//! some of them slower, and none quicker than its work. Trimming looks at 1,024
//! rows of a run at most now, which takes about as long as the rest of a commit in
//! a test build. The whole run took thirty times as long.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_drisl::Encoder;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{RecordWrite, Store};
use solarpds_syntax::Tid;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:tttttttttttttttttttttttt";
const DAY: u64 = 24 * 60 * 60 * 1_000_000;
const NOW: u64 = 1_800_000_000_000_000;
const EVENTS: i64 = 20_000;
const COMMITS: u64 = 30;

fn write(store: &Store, n: u64, clock: u64) {
    let mut record = Vec::new();
    Encoder::new(&mut record)
        .map(2)
        .text("text")
        .text(&format!("{n}"))
        .text("$type")
        .text("app.bsky.feed.post");
    let rkey = Tid::from_parts(NOW + n, 0).unwrap().to_string();
    store
        .write(
            DID,
            &[RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey: &rkey,
                record: &record,
            }],
            clock,
        )
        .unwrap();
}

/// The time the quickest of `COMMITS` commits takes at `NOW` with the log full
/// of events stamped at `stamp`, and how many rows the trimming query steps over.
fn commits_with_log_at(name: &str, stamp: u64) -> (Duration, i64) {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x74; 32]).unwrap();
    // The account's own first events are stamped with the rest.
    store.create_account(DID, &key, stamp).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    {
        let mut conn = rusqlite::Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        let mut insert = tx
            .prepare("INSERT INTO event (account, time, frame) VALUES (?1, ?2, ?3)")
            .unwrap();
        // A commit frame of a few kilobytes.
        let frame = vec![0x5au8; 3000];
        for n in 0..EVENTS {
            insert
                .execute((account.id, (stamp + n as u64) as i64, &frame))
                .unwrap();
        }
        drop(insert);
        tx.commit().unwrap();
    }
    // How far the query walks for this log, as the commit will run it.
    let conn = rusqlite::Connection::open(&path).unwrap();
    let first: i64 = conn
        .query_row("SELECT min(seq) FROM event", [], |r| r.get(0))
        .unwrap();
    let ahead = (NOW + 3 * DAY) as i64;
    let after: Option<i64> = conn
        .query_row(
            "SELECT seq FROM event WHERE seq > ?1 AND time <= ?2 ORDER BY seq LIMIT 1",
            (first, ahead),
            |r| r.get(0),
        )
        .ok();
    let walked = after.map_or(EVENTS, |a| a - first);
    drop(conn);

    let quickest = (0..COMMITS)
        .map(|n| {
            let began = Instant::now();
            write(&store, n, NOW + n * 1_000_000);
            began.elapsed()
        })
        .min();
    (quickest.unwrap(), walked)
}

#[test]
fn trimming_costs_a_bounded_amount_per_commit() {
    let (normal, _) = commits_with_log_at("rev6-trim-normal", NOW - DAY);
    let (far, walked) = commits_with_log_at("rev6-trim-far-ahead", NOW + 365 * DAY);
    println!(
        "per commit: log a day old {normal:?}; log a year ahead {far:?}; the far-ahead query \
         steps over {walked} rows before the first event it can use"
    );
    assert!(
        far < 8 * normal,
        "with the log stamped a year ahead a commit takes {far:?}, against {normal:?} with the \
         same log stamped a day back: trimming walks {walked} rows of the event log a commit"
    );
}
