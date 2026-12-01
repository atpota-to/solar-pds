//! Review: import promises that "what is stored may not pass twice what was
//! sent" (plus a megabyte of slack), so that a hostile repo cannot fill the
//! disk. The `record_blob` rows added in schema 3 are not counted. Each
//! blob reference in a record becomes a row that repeats the record's
//! collection and record key, twice over with its index, so a record of
//! blob references at a long path is stored many times over.
//!
//! Run: `cargo test --release -p solarpds-store --test review_amplification -- --nocapture`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir, car_of};
use solarpds_drisl::{Cid, Encoder};
use solarpds_store::{ImportOptions, Store};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

/// A record of `n` maps in the shortest form a blob reference takes, each
/// naming a different blob, with `$type` `kind`.
fn record_of_references(seed: u8, n: u32, kind: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = Encoder::new(&mut out);
    e.map(2).text("refs").array(n as usize);
    for i in 0..n {
        let cid = Cid::of_raw(&[&[seed][..], &i.to_le_bytes()].concat());
        e.map(4)
            .text("ref")
            .link((&cid).into())
            .text("size")
            .int(0)
            .text("$type")
            .text(kind)
            .text("mimeType")
            .text("");
    }
    e.text("$type").text("x.y.z");
    out
}

fn on_disk(dir: &TempDir) -> u64 {
    std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().len())
        .sum()
}

/// Imports four records of 20,000 references each, at the longest path
/// there can be, and returns (bytes sent, references found, store growth).
fn import_references(kind: &str) -> (u64, i64, u64) {
    // The longest collection and record key a path may have.
    let collection = format!(
        "{}.{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(63),
        "e".repeat(60)
    );
    let mut records = BTreeMap::new();
    for r in 0..4u8 {
        let rkey = format!("{}{}", char::from(b'a' + r), "r".repeat(511));
        let bytes = record_of_references(r, 20_000, kind);
        records.insert(
            format!("{collection}/{rkey}"),
            (Cid::of_drisl(&bytes), bytes),
        );
    }
    let repo = Repo::from_records(
        DID,
        records,
        Tid::from_parts(1_700_000_000_000_000, 0).unwrap(),
    );
    let car = car_of(&repo.commit_cid, &repo.blocks());

    let dir = TempDir::new(&format!("review-amplification-{kind}"));
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let empty = on_disk(&dir);
    // Changed from the reviewer's, which expected the import to go in: with
    // the references counted, this one is refused as too much repetition,
    // and a refused import leaves nothing behind.
    match store.import_repo(&mut &car[..], &ImportOptions::default()) {
        Ok(report) => assert_eq!(report.records, 4),
        Err(solarpds_store::ImportError::TooMuchRepetition) => {}
        Err(other) => panic!("{other}"),
    }
    let refs: i64 = rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .query_row("SELECT count(*) FROM record_blob", [], |r| r.get(0))
        .unwrap();
    drop(store);
    // Saturating: when the import is refused, closing the store removes
    // its write-ahead log and the files end smaller than they began.
    let grown = on_disk(&dir).saturating_sub(empty);
    println!(
        "$type {kind}: sent {} bytes; {refs} references; the store grew by {grown} bytes ({:.1}x)",
        car.len(),
        grown as f64 / car.len() as f64
    );
    (car.len() as u64, refs, grown)
}

/// Twice what was sent and a megabyte of slack, as import promises, and a
/// megabyte more for SQLite's own pages.
fn allowed(sent: u64) -> u64 {
    2 * sent + 2 * 1024 * 1024
}

/// The same records with `$type` `blox`: not references, and the store
/// stays within what import allows. This passes.
#[test]
fn control_without_references() {
    let (sent, refs, grown) = import_references("blox");
    assert_eq!(refs, 0);
    assert!(grown <= allowed(sent), "{grown} > {}", allowed(sent));
}

#[test]
fn blob_references_are_not_counted_against_what_was_sent() {
    let (sent, refs, grown) = import_references("blob");
    // Changed from the reviewer's, which counted 80,000 references kept.
    assert!(refs == 80_000 || refs == 0, "{refs}");
    assert!(
        grown <= allowed(sent),
        "a {sent} byte repo grew the store by {grown} bytes, past the {} import allows",
        allowed(sent)
    );
}
