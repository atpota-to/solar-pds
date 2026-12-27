//! What a write to a space costs the disk, read off the write-ahead log: a
//! frame for each page written, and one sync for each commit, since the store
//! syncs at every one (`synchronous=FULL`) but those that say what a host has
//! heard.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use rusqlite::Connection;
use solarpds_store::Store;
use solarpds_store::space::{Listener, MAX_LISTENERS, Outcome, SpaceWrite};
use solarpds_syntax::{Did, Tid};
use space_support::{
    ALICE, BOB, FAR, PERSONAL, START, account, host, make_tables, put, record, space, uri,
};
use std::path::Path;

/// The pages and the commits in the log.
fn logged(db: &Path) -> (usize, usize) {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    let wal = std::fs::read(wal).unwrap();
    if wal.is_empty() {
        return (0, 0);
    }
    let word = |at: usize| u32::from_be_bytes(wal[at..at + 4].try_into().unwrap());
    let frame = 24 + word(8) as usize;
    // Frames left from before the log was last begun again have other salts.
    let salts = &wal[16..24];
    let live: Vec<usize> = (32..wal.len())
        .step_by(frame)
        .take_while(|at| at + frame <= wal.len() && &wal[at + 8..at + 16] == salts)
        .collect();
    let commits = live.iter().filter(|at| word(**at + 4) != 0).count();
    (live.len(), commits)
}

#[test]
fn a_write_is_one_sync_and_a_few_pages_however_much_the_repo_holds() {
    let dir = TempDir::new("space-costs");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let bob = account(&store, BOB, true);
    make_tables(&store, &alice);
    let conn = Connection::open(&db).unwrap();
    let begin = || {
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        assert_eq!(logged(&db), (0, 0));
    };
    let (own, far) = (uri(ALICE, "own"), uri(FAR, "one"));
    host(&db, &alice, &own, PERSONAL);
    // Two thousand records in each, and others' repos besides.
    let text = "x".repeat(300);
    let bytes = record("com.example.note", &text, &[]);
    for (who, uri) in [(&alice, &own), (&alice, &far), (&bob, &far)] {
        for round in 0..10 {
            let paths: Vec<String> = (0..200)
                .map(|n| format!("com.example.note/{round:02}{n:03}"))
                .collect();
            let writes: Vec<SpaceWrite<'_>> = paths.iter().map(|at| put(at, &bytes)).collect();
            store.space_write(who, space(uri), &writes, START).unwrap();
        }
    }
    for owed in store.space_owed(10).unwrap() {
        store.space_outcome(&owed, Outcome::Told, START).unwrap();
    }

    let mut costs = [Vec::new(), Vec::new()];
    for n in 0..50 {
        for (k, uri) in [&own, &far].into_iter().enumerate() {
            let at = format!("com.example.note/{:02}{:03}x", n % 10, n * 3);
            begin();
            let done = store
                .space_write(&alice, space(uri), &[put(&at, &bytes)], START + n)
                .unwrap()
                .unwrap();
            let (pages, commits) = logged(&db);
            assert_eq!(commits, 1, "one sync");
            costs[k].push(pages);
            // That the host has heard is a page and its index, and no sync:
            // the next write has it on the disk.
            begin();
            if !done.told {
                let owed = store.space_owed(1).unwrap();
                store
                    .space_outcome(&owed[0], Outcome::Told, START + n)
                    .unwrap();
            }
            assert_eq!(logged(&db), if done.told { (0, 0) } else { (2, 1) });
        }
    }
    // Elsewhere: the record and its index, the set hash, the operation, the
    // head, and that its host is owed word. In one's own space also the space's
    // revision, and the writer with its index. Now and then a page is full and
    // is split, or the file grows.
    for (k, pages) in [9, 6].into_iter().enumerate() {
        costs[k].sort_unstable();
        let (usual, most) = (costs[k][25], costs[k][49]);
        println!("{usual} pages as a rule, {most} at most");
        assert_eq!(usual, pages, "{costs:?}");
        assert!(most <= pages + 8, "{costs:?}");
    }
}

/// The same for a space's own half, with as many services listening as can and
/// some thousands of writers.
#[test]
fn word_from_elsewhere_is_one_sync_and_a_renewal_is_none() {
    let dir = TempDir::new("space-costs-host");
    let db = dir.file("s.db");
    let store = Store::open(&db).unwrap();
    let alice = account(&store, ALICE, true);
    let conn = Connection::open(&db).unwrap();
    let own = uri(ALICE, "own");
    let policy = r#"{"$type":"com.atproto.memberspace.policy","publicWrite":true}"#;
    make_tables(&store, &alice);
    host(&db, &alice, &own, policy);
    conn.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
         INSERT INTO space_writer (space, did, repo_rev, data, space_rev)
         SELECT s.id, 'did:web:n' || i || '.test', 1, randomblob(32), i
         FROM n, space s WHERE s.host IS NOT NULL",
    )
    .unwrap();
    let begin = || {
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    };
    let hosted = store.hosted_space(space(&own)).unwrap().unwrap();
    let listen = |n: usize, until: u64| {
        let listener = Listener {
            endpoint: &format!("https://n{n}.test/"),
            token: "secret",
            who: &format!("did:web:n{n}.test"),
            expires_micros: until,
        };
        store.space_listen(&hosted, listener, START).unwrap();
    };
    for n in 0..MAX_LISTENERS {
        listen(n, START + 1_000_000);
    }
    begin();
    for n in 0..MAX_LISTENERS {
        listen(n, START + 2_000_000);
    }
    assert_eq!(logged(&db), (0, 0));

    let mut costs = Vec::new();
    for n in 0..50 {
        let who = format!("did:web:n{}.test", n * 97 + 1);
        begin();
        store
            .space_wrote(
                &hosted,
                None,
                Did::new(&who).unwrap(),
                Tid::from_parts(START + n, 0).unwrap(),
                &[7; 32],
                START + n,
            )
            .unwrap()
            .unwrap();
        let (pages, commits) = logged(&db);
        assert_eq!(commits, 1, "one sync");
        costs.push(pages);
    }
    // The space's revision, the writer, and its place in the index before and
    // after. Now and then a page is full and is split, as above.
    costs.sort_unstable();
    let (usual, most) = (costs[25], costs[49]);
    println!("{usual} pages as a rule, {most} at most");
    assert_eq!(usual, 4, "{costs:?}");
    assert!(most <= 4 + 8, "{costs:?}");
}
