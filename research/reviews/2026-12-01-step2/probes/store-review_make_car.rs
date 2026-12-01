//! Review helper, not a test: writes a repo whose posts show blobs of the
//! sizes asked for, and the blob files, for the probes that run the real
//! binary. `REVIEW_OUT=<dir> REVIEW_SIZES=200000,3000000 cargo test -p
//! solarpds-store --test review_make_car -- --ignored --nocapture`
//! writes <dir>/repo.car, <dir>/blobs/<cid> and prints the DID and CIDs.
//! `REVIEW_COUNT=<n>` adds n ordinary records (default 10).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::Repo;
use solarpds_drisl::Cid;

#[test]
#[ignore]
fn make() {
    let out = std::env::var("REVIEW_OUT").unwrap();
    let sizes: Vec<usize> = std::env::var("REVIEW_SIZES")
        .unwrap()
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    let mime = std::env::var("REVIEW_MIME").unwrap_or_else(|_| "image/jpeg".into());
    let blobs: Vec<(Vec<u8>, &str)> = sizes
        .iter()
        .enumerate()
        .map(|(n, &size)| {
            let bytes: Vec<u8> = (0..size).map(|i| ((i * 7 + n * 13) % 251) as u8).collect();
            (bytes, mime.as_str())
        })
        .collect();
    let did = "did:plc:reviewreviewreviewreview";
    let count: usize = std::env::var("REVIEW_COUNT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let repo = Repo::build_with_blobs(did, count, 5, &blobs);
    std::fs::create_dir_all(format!("{out}/blobs")).unwrap();
    std::fs::write(format!("{out}/repo.car"), repo.car()).unwrap();
    println!("did {did}");
    for (bytes, _) in &blobs {
        let cid = Cid::of_raw(bytes);
        std::fs::write(format!("{out}/blobs/{cid}"), bytes).unwrap();
        println!("blob {cid} {}", bytes.len());
    }
}
