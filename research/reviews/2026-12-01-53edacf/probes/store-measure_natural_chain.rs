//! Probe, not a finding test: how long one refresh takes as a session ages.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use std::time::Instant;

const DID: &str = "did:plc:ssssssssssssssssssssssss";
const NOW: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 3600 * 1_000_000;
const DAY: u64 = 24 * HOUR;
const GRACE: u64 = 2 * HOUR;

#[test]
fn probe_natural_chain() {
    let dir = TempDir::new("review11-probe-natural");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store
        .create_app_password(&account, "phone", false, NOW)
        .unwrap();
    store
        .keep_refresh_token("t0", &account, "phone", NOW + 90 * DAY, NOW)
        .unwrap();
    let n: usize = std::env::var("CHAIN").ok().and_then(|v| v.parse().ok()).unwrap_or(600);
    let began = Instant::now();
    for i in 0..n {
        let now = NOW + (i as u64 + 1) * 2 * HOUR;
        let t = Instant::now();
        let used = store
            .use_refresh_token(&format!("t{i}"), &format!("t{}", i + 1), now, GRACE, now + 90 * DAY)
            .unwrap();
        assert!(used.is_some(), "refresh {i}");
        if (i + 1) % 100 == 0 {
            eprintln!("refresh {}: {:?}", i + 1, t.elapsed());
        }
    }
    eprintln!("{n} refreshes in {:?}", began.elapsed());
    let rows: i64 = rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .query_row("SELECT count(*) FROM refresh_token", [], |r| r.get(0))
        .unwrap();
    eprintln!("rows kept: {rows}");
}
