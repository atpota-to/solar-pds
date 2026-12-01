//! Review harness: writes repos as CAR files, for importing into a store that
//! a real `solarpds serve` process is then pointed at.
//!
//! Does nothing unless `REVIEW_FIXTURES` names a directory.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::Repo;
use solarpds_drisl::{Cid, Encoder};
use solarpds_syntax::Tid;
use std::collections::BTreeMap;

fn posts(did: &str, count: u64, text_len: usize) -> Repo {
    let mut records = BTreeMap::new();
    for n in 0..count {
        let mut bytes = Vec::new();
        Encoder::new(&mut bytes)
            .map(3)
            .text("n")
            .int(n as i64)
            .text("text")
            .text(&"y".repeat(text_len))
            .text("$type")
            .text("app.bsky.feed.post");
        let rkey = Tid::from_parts(1_700_000_000_000_000 + n, 0).unwrap();
        records.insert(
            format!("app.bsky.feed.post/{rkey}"),
            (Cid::of_drisl(&bytes), bytes),
        );
    }
    Repo::from_records(
        did,
        records,
        Tid::from_parts(1_800_000_000_000_000, 0).unwrap(),
    )
}

#[test]
fn write_fixture_cars() {
    let Ok(dir) = std::env::var("REVIEW_FIXTURES") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The repo the server tests use: a few hundred small records.
    let small = Repo::build("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", 200, 21);
    std::fs::write(dir.join("small.car"), small.car()).unwrap();
    std::fs::write(
        dir.join("small.txt"),
        format!(
            "{}\n{}\n{}\n",
            small.commit_cid,
            small.commit.rev,
            small.records.keys().cloned().collect::<Vec<_>>().join("\n")
        ),
    )
    .unwrap();
    // About thirty megabytes of large records.
    let large = posts("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb", 400, 80_000);
    std::fs::write(dir.join("large.car"), large.car()).unwrap();
    // Many ordinary-sized records, as a long-lived account has.
    let count = std::env::var("REVIEW_MANY")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60_000);
    let many = posts("did:plc:cccccccccccccccccccccccc", count, 300);
    std::fs::write(dir.join("many.car"), many.car()).unwrap();
}
