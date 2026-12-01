//! Review of a946f79: a cleanup that loses the write lock between removing
//! the rows and removing the files leaves the files for ever.
//!
//! `clear_unused_blobs` (crates/store/src/blob.rs) now removes the rows of
//! unused blobs in one transaction, commits, and then removes each file in a
//! transaction of its own, taking the write lock again for every file. If
//! another process takes the write lock in between and holds it past the
//! busy timeout (5 s), as an import does, the next `BEGIN IMMEDIATE` fails
//! and the function returns with the rows gone and the files still there.
//! Nothing finds them again: every later cleanup starts from the rows. Before
//! this commit the files went straight after the rows, needing no lock, so
//! only a crash in between could strand one.
//!
//! Here a second connection waits for the rows to go and then takes the
//! write lock for six seconds, as a long write in another process would.
//! It has to win the lock in one of the short gaps between the per-file
//! transactions, so the test makes enough files for there to be many gaps.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_drisl::Cid;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
const NOW: u64 = 1_800_000_000_000_000;
const HOUR: u64 = 60 * 60 * 1_000_000;
const BLOBS: u32 = 5000;

#[test]
fn a_cleanup_cut_short_leaves_no_file_without_a_row() {
    let dir = TempDir::new("review5-cleanup-strands");
    let path = dir.file("s.db");
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4c; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();

    // Unused blobs taken in two hours before the cleanup: rows and files,
    // as `upload_blob` leaves them.
    let blobs = dir.file(&format!("s.db.blobs/{DID}"));
    std::fs::create_dir_all(&blobs).unwrap();
    {
        let mut conn = rusqlite::Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        let mut insert = tx
            .prepare(
                "INSERT INTO blob (account, cid, mime, size, added)
                 VALUES (?1, ?2, 'image/png', 4, ?3)",
            )
            .unwrap();
        for n in 0..BLOBS {
            let cid = Cid::of_raw(&n.to_le_bytes());
            std::fs::write(blobs.join(cid.to_string()), n.to_le_bytes()).unwrap();
            insert
                .execute((account.id, cid.as_bytes().as_slice(), NOW as i64))
                .unwrap();
        }
        drop(insert);
        tx.commit().unwrap();
    }

    // Another process: once the rows have gone, it takes the write lock as
    // soon as it is free, and keeps it a while.
    let other_path = path.clone();
    let other = std::thread::spawn(move || {
        let conn = rusqlite::Connection::open(&other_path).unwrap();
        conn.busy_timeout(Duration::ZERO).unwrap();
        let began = Instant::now();
        loop {
            let left: i64 = conn
                .query_row("SELECT count(*) FROM blob", [], |row| row.get(0))
                .unwrap();
            if left == 0 {
                break;
            }
            assert!(began.elapsed() < Duration::from_secs(60));
        }
        let won = loop {
            if conn.execute_batch("BEGIN IMMEDIATE").is_ok() {
                break true;
            }
            if began.elapsed() > Duration::from_secs(60) {
                break false;
            }
        };
        if won {
            std::thread::sleep(Duration::from_secs(6));
            conn.execute_batch("COMMIT").unwrap();
        }
        won
    });

    let first = store.clear_unused_blobs(NOW + 2 * HOUR);
    let won = other.join().unwrap();
    // A later cleanup, with nobody in the way.
    let second = store.clear_unused_blobs(NOW + 3 * HOUR);
    drop(store);
    let reopened = Store::open(&path).unwrap();
    drop(reopened);

    let rows: i64 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row("SELECT count(*) FROM blob", [], |row| row.get(0))
        .unwrap();
    let files = std::fs::read_dir(&blobs).unwrap().count();
    assert!(
        rows > 0 || files == 0,
        "{files} blob files are left with no row, so no cleanup will ever find them \
         (first cleanup: {first:?}; the other connection won the lock: {won}; second \
         cleanup: {second:?}; and the store was opened again)"
    );
}
