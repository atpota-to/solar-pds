//! Review of step 3: events are trimmed by the wall-clock time they were
//! written at, not by their age.
//!
//! `trim_events` deletes `WHERE time < now - 3 days ORDER BY seq LIMIT 64`,
//! and `time` is whatever the clock said. A Raspberry Pi has no clock of
//! its own: until it reaches a time server it runs from the time it last
//! saved, which after a few days off is days behind. Events written then
//! are stamped days in the past, and the first write after the clock is
//! put right deletes them, though they are minutes old. They sit in the
//! middle of the log, so the oldest event kept does not move, and a reader
//! whose cursor is before them is not told it missed anything
//! (`OutdatedCursor` is sent only for a cursor before the oldest event).
//!
//! Changed from the reviewer's only in unwrapping `Committed::seq`, which
//! is now `None` when a write commits nothing.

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

const DID: &str = "did:plc:tttttttttttttttttttttttt";
const DAY: u64 = 24 * 60 * 60 * 1_000_000;
const MINUTE: u64 = 60 * 1_000_000;
const NOW: u64 = 1_800_000_000_000_000;

fn post(n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    Encoder::new(&mut out)
        .map(2)
        .text("text")
        .text(&format!("{n}"))
        .text("$type")
        .text("app.bsky.feed.post");
    out
}

fn write(store: &Store, n: u64, clock: u64) -> i64 {
    let rkey = Tid::from_parts(NOW + n, 0).unwrap().to_string();
    let record = post(n);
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
        .unwrap()
        .seq
        .unwrap()
}

#[test]
fn events_a_minute_old_are_not_trimmed_because_the_clock_was_behind() {
    let dir = TempDir::new("review3-clock-trim");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x46; 32]).unwrap();
    // The account and some posts, an hour ago, with the clock right.
    store.create_account(DID, &key, NOW - 60 * MINUTE).unwrap();
    for n in 0..10 {
        write(&store, n, NOW - 60 * MINUTE + n);
    }
    // The box restarts and, before it reaches a time server, its clock
    // says it is a week ago. Twenty posts are made in that minute.
    let mut written_while_behind = Vec::new();
    for n in 10..30 {
        written_while_behind.push(write(&store, n, NOW - 7 * DAY + n));
    }
    // The clock is put right, and one more post is made, a minute later.
    let last = write(&store, 30, NOW + MINUTE);

    let kept: Vec<i64> = store
        .events_after(0, 1000)
        .unwrap()
        .into_iter()
        .map(|(seq, _)| seq)
        .collect();
    let lost: Vec<i64> = written_while_behind
        .iter()
        .copied()
        .filter(|seq| !kept.contains(seq))
        .collect();
    assert!(
        lost.is_empty(),
        "events at most two minutes old were trimmed: {lost:?}; the log now runs {:?}..={last} \
         with a hole in the middle that no OutdatedCursor reports",
        kept.first()
    );
}
