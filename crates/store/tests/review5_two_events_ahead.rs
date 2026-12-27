//! Review of a946f79: two events stamped while the clock was ahead stop the
//! log from being trimmed by age, as one did before the fix.
//!
//! `trim_events` (crates/store/src/write.rs) now counts an event stamped
//! more than the keep period ahead as old if the event after it is not also
//! that far ahead: a "lone" one. Two in a row are not lone, since each is
//! followed by one far ahead or is the second of the pair, so trimming
//! stops at the first of them, exactly as review4_clock_ahead_stops_trimming
//! showed for one. Running `identity` twice with a wrong clock is enough
//! (or once, plus `create-account` for a second account). The log then
//! grows by every event until `MAX_EVENTS_KEPT` (20,000) stops it, whatever
//! the keep period says.
//!
//! The same scenario as review4_clock_ahead_stops_trimming, with a second
//! `identity` a minute after the first.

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

const DID: &str = "did:plc:zzzzzzzzzzzzzzzzzzzzzzzz";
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

#[test]
fn two_events_from_a_clock_once_ahead_do_not_stop_trimming() {
    let dir = TempDir::new("review5-two-ahead");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4b; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    // Two commands with the clock a year ahead.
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
    let ahead = NOW + 365 * DAY;
    store
        .set_identity(DID, Some("z.test"), &doc, ahead)
        .unwrap();
    store
        .set_identity(DID, Some("z.test"), &doc, ahead + 60_000_000)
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
    // Changed from the reviewer's, which took the numbers to have no gaps.
    let kept = store.events_after(0, 1000).unwrap().len();
    assert!(
        kept <= 200,
        "{kept} events kept (seq {oldest} to {newest}) after ten days of 50 writes a day, \
         where three days' worth is about 150"
    );
}
