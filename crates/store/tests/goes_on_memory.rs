//! A write that takes out twenty megabytes while exports are going on takes no more memory
//! for them than they may have.
//!
//! This is the only test in its file, since it looks at the memory of the whole program.
//! That is read from /proc, so on Linux alone.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod goes_on_support;

use common::TempDir;
use goes_on_support::{DID, START, gone, key, make_posts};
use solarpds_store::{Error, Store};

/// How many records go at once, which is as many as a write may have, and how large each is.
const RECORDS: usize = 200;
const SIZE: usize = 100_000;

/// The most memory that this program has ever had, in KiB.
fn most() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with("VmHWM"));
    let number = line.unwrap().split_whitespace().nth(1).unwrap();
    number.parse().unwrap()
}

#[test]
fn a_batch_of_large_records_goes() {
    let dir = TempDir::new("goes-on-memory");
    let store = Store::open(&dir.file("a.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    // A few at a time, or making them would take as much memory as what this looks for.
    for n in (0..RECORDS).step_by(10) {
        make_posts(&store, n..n + 10, 10, START + 1, &|_| "x".repeat(SIZE));
    }
    let account = store.account(DID).unwrap().unwrap();
    let mut exports: Vec<_> = (0..4).map(|_| store.export_start(&account, None)).collect();
    let mut out = Vec::new();
    for export in &mut exports {
        assert!(store.export_next(export, &mut out, 1).unwrap());
    }

    let before = most();
    let rkeys: Vec<String> = (0..RECORDS).map(|n| format!("{n:05}")).collect();
    let writes: Vec<_> = rkeys.iter().map(|rkey| gone(rkey)).collect();
    store.write(DID, &writes, START + 2).unwrap();
    let after = most();
    println!("{before} KiB before, {after} KiB after");
    // All of it for all four would be 80,000. The write itself has its own needs.
    assert!(after - before < 4 * 1024, "{before} KiB, then {after}");

    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(store.counts_of(&account).unwrap().1, 0);
    for export in &mut exports {
        let ended = store.export_next(export, &mut out, 1);
        assert!(matches!(ended, Err(Error::Changed)), "{ended:?}");
    }
}
