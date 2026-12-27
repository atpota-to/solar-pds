//! Review of the step 3 fixes: one event stamped while the clock was ahead
//! stops the log from being trimmed until real time passes that stamp, and
//! gives every later event the same wrong time.
//!
//! `append_event` stamps an event with the newest event's time when the
//! clock is behind it, and `trim_events` stops at the first event young
//! enough to keep. Together they mean that a single event written while the
//! clock was ahead, by a year say, makes every later event a year ahead
//! too, and none of them is old enough to trim until a year and three days
//! have passed. The log grows by every event written in that year, and
//! every frame's `time` reads a year ahead.
//!
//! A command that makes no commit is enough, so revisions are not affected
//! and relays go on taking the account's commits: here `identity` (an
//! `#identity` event) is run once with the clock a year ahead, and then the
//! clock is right for ten days of writes, 50 a day. With events kept for
//! three days, about 150 should be left; all 500 are.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_drisl::{Encoder, Value};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{RecordWrite, Store};
use solarpds_syntax::Tid;

const DID: &str = "did:plc:yyyyyyyyyyyyyyyyyyyyyyyy";
const DAY: u64 = 24 * 60 * 60 * 1_000_000;
const NOW: u64 = 1_800_000_000_000_000;

fn write(store: &Store, n: u64, clock: u64) -> i64 {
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
        .unwrap()
        .seq
        .unwrap()
}

/// The `time` of an event's frame.
fn frame_time(frame: &[u8]) -> String {
    let split = (1..frame.len().min(64))
        .find(|&n| Value::decode(&frame[..n]).is_ok())
        .unwrap();
    match Value::decode(&frame[split..]).unwrap().get("time") {
        Some(Value::Text(t)) => t.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_clock_once_ahead_does_not_stop_trimming() {
    let dir = TempDir::new("review4-clock-ahead");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4a; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    // One command with the clock a year ahead: a new handle.
    // Changed from the reviewer's, which stored a document naming no key:
    // the store now signs only with the key the account's document names,
    // so the document here names it, as a real one does.
    let json = format!(
        r##"{{"id":"{DID}","verificationMethod":[{{"id":"#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key.public().to_multikey()
    );
    let mut doc = Vec::new();
    assert!(
        solarpds_drisl::from_json(json.as_bytes())
            .unwrap()
            .encode(&mut doc)
    );
    store
        .set_identity(DID, Some("y.test"), &doc, NOW + 365 * DAY)
        .unwrap();
    // Then ten days of writes with the clock right, 50 a day.
    let mut n = 0;
    for day in 1..=10 {
        for i in 0..50 {
            write(&store, n, NOW + day * DAY + i * 1_000_000);
            n += 1;
        }
    }
    let (oldest, newest) = store.event_range().unwrap().unwrap();
    let last = store.events_after(newest - 1, 1).unwrap();
    // Changed from the reviewer's, which took the numbers to have no gaps.
    let kept = store.events_after(0, 1000).unwrap().len();
    assert!(
        kept <= 200,
        "{kept} events kept (seq {oldest} to {newest}) after ten days of 50 writes a day, \
         where three days' worth is about 150; the newest, written on day 10, is stamped {}",
        frame_time(&last[0].1)
    );
}
