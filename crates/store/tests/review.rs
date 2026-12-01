//! Review findings against the store, each as a test that fails while the
//! finding stands.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir};
use solarpds_drisl::{Cid, Encoder};
use solarpds_repo::CarReader;
use solarpds_store::{Error, ImportOptions, Store};
use solarpds_syntax::Tid;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

fn posts(count: u64) -> Repo {
    let mut records = BTreeMap::new();
    for n in 0..count {
        let mut bytes = Vec::new();
        Encoder::new(&mut bytes)
            .map(3)
            .text("n")
            .int(n as i64)
            .text("text")
            .text(&"y".repeat(300))
            .text("$type")
            .text("app.bsky.feed.post");
        let rkey = Tid::from_parts(1_700_000_000_000_000 + n, 0).unwrap();
        records.insert(
            format!("app.bsky.feed.post/{rkey}"),
            (Cid::of_drisl(&bytes), bytes),
        );
    }
    Repo::from_records(
        DID,
        records,
        Tid::from_parts(1_800_000_000_000_000, 0).unwrap(),
    )
}

/// How long one call for "what is new since the revision the repo is at"
/// takes: the fastest of several, in a store holding a repo of `count`
/// records. The answer is the commit and nothing else, a few hundred bytes.
fn time_of_an_empty_diff(name: &str, count: u64) -> (Duration, usize) {
    let dir = TempDir::new(name);
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let repo = posts(count);
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let mut best = Duration::MAX;
    let mut size = 0;
    for _ in 0..7 {
        let mut export = store.export_start(&account, Some(account.rev));
        let mut out = Vec::new();
        let began = Instant::now();
        // The listener makes exactly this call while holding the lock that
        // every other request needs.
        let more = store.export_next(&mut export, &mut out, 64 * 1024).unwrap();
        best = best.min(began.elapsed());
        assert!(!more);
        size = out.len();
    }
    (best, size)
}

/// FINDING: `getRepo?since=` with nothing newer than `since` reads every node
/// and record of the repo in ONE `export_next` call, because a piece only
/// ends when it has bytes to show for itself. The listener holds the store's
/// lock for the whole of that call, so a 120-byte request buys a scan of the
/// whole repo during which nobody else is served, and it can be repeated
/// without limit.
///
/// The work one call does should not grow with the size of the repo when what
/// it returns does not.
#[test]
fn a_diff_with_nothing_new_does_not_read_the_whole_repo() {
    let (small, small_bytes) = time_of_an_empty_diff("since-small", 2_000);
    let (large, large_bytes) = time_of_an_empty_diff("since-large", 40_000);
    // The same few hundred bytes come back from both.
    assert_eq!(small_bytes, large_bytes);
    assert!(small_bytes < 1_000, "{small_bytes}");
    let ratio = large.as_secs_f64() / small.as_secs_f64();
    assert!(
        ratio < 5.0,
        "one call that returns {large_bytes} bytes took {large:?} in a repo of 40 000 records \
         and {small:?} in one of 2 000: {ratio:.1} times as long, for 20 times the records"
    );
}

/// FINDING: `export_next` checks that the commit has not changed and then
/// reads the commit, the nodes and the records with separate statements and
/// no transaction around them. Another connection (the command line, in
/// another process) that commits between two of those statements is not
/// noticed if this was the export's last piece: the call returns `Ok(false)`
/// and the CAR pairs one repo's commit with another repo's blocks.
///
/// Nothing in the tree writes to an existing account yet, so this is latent;
/// the write is stood in for the way the server's own tests do it.
#[test]
fn a_piece_of_an_export_is_read_from_one_moment() {
    let dir = TempDir::new("export-race");
    let path = dir.file("s.db");
    let mut store = Store::open(&path).unwrap();
    // Two states of the same account: different records, so different
    // nodes and a different commit.
    let one = Repo::build(DID, 40, 1);
    let two = Repo::build(DID, 40, 2);
    store
        .import_repo(&mut &one.car()[..], &ImportOptions::default())
        .unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        let path = path.clone();
        let states: Vec<_> = [&one, &two]
            .iter()
            .map(|repo| {
                (
                    repo.commit_cid,
                    repo.commit_bytes.clone(),
                    repo.commit.data,
                    repo.nodes.clone(),
                    repo.records.clone(),
                )
            })
            .collect();
        std::thread::spawn(move || {
            let mut conn = rusqlite::Connection::open(&path).unwrap();
            conn.busy_timeout(Duration::from_secs(10)).unwrap();
            // Only to make the writes quick; it changes nothing about what a
            // reader may see.
            conn.pragma_update(None, "synchronous", "OFF").unwrap();
            let mut turn = 1;
            while !stop.load(Ordering::Relaxed) {
                let (commit, commit_bytes, data, nodes, records) = &states[turn % 2];
                turn += 1;
                // One transaction: the account goes from one whole repo to
                // the other, as a commit of writes would take it.
                let tx = conn.transaction().unwrap();
                tx.execute(
                    "UPDATE account SET commit_cid = ?1, commit_bytes = ?2, data_cid = ?3",
                    (
                        commit.as_bytes().as_slice(),
                        commit_bytes.as_slice(),
                        data.as_bytes().as_slice(),
                    ),
                )
                .unwrap();
                tx.execute("DELETE FROM node", []).unwrap();
                tx.execute("DELETE FROM record", []).unwrap();
                for (cid, bytes) in nodes {
                    tx.execute(
                        "INSERT INTO node (account, cid, bytes, rev) VALUES (1, ?1, ?2, 5)",
                        (cid.as_bytes().as_slice(), bytes.as_slice()),
                    )
                    .unwrap();
                }
                for (path, (cid, bytes)) in records {
                    let (collection, rkey) = path.split_once('/').unwrap();
                    tx.execute(
                        "INSERT INTO record (account, collection, rkey, cid, bytes, rev) \
                         VALUES (1, ?1, ?2, ?3, ?4, 5)",
                        (
                            collection,
                            rkey,
                            cid.as_bytes().as_slice(),
                            bytes.as_slice(),
                        ),
                    )
                    .unwrap();
                }
                tx.commit().unwrap();
            }
        })
    };

    let blocks_of = |repo: &Repo| -> BTreeSet<Cid> { repo.blocks().iter().map(|b| b.0).collect() };
    let (blocks_one, blocks_two) = (blocks_of(&one), blocks_of(&two));
    let began = Instant::now();
    let (mut whole, mut noticed, mut mixed) = (0u32, 0u32, None);
    while began.elapsed() < Duration::from_secs(3) && mixed.is_none() {
        let Some(account) = store.account(DID).unwrap() else {
            continue;
        };
        let mut export = store.export_start(&account, None);
        let mut out = Vec::new();
        // One call takes all of a repo this small.
        match store.export_next(&mut export, &mut out, usize::MAX) {
            Err(Error::Changed) => noticed += 1,
            Err(other) => panic!("{other}"),
            Ok(more) => {
                assert!(!more);
                let reader = CarReader::new(&out).unwrap();
                let root = reader.roots()[0];
                let got: BTreeSet<Cid> = reader.map(|block| block.unwrap().0).collect();
                let expected = if root == one.commit_cid {
                    &blocks_one
                } else {
                    &blocks_two
                };
                if &got == expected {
                    whole += 1;
                } else {
                    mixed = Some(format!(
                        "after {whole} good exports and {noticed} refused as changed, one came \
                         back Ok with the commit of one repo and {} blocks, of which {} belong \
                         to the other repo",
                        got.len(),
                        got.difference(expected).count()
                    ));
                }
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    assert!(whole > 0, "no export ever succeeded");
    if let Some(mixed) = mixed {
        panic!("{mixed}");
    }
}
