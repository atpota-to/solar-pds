//! Review of 31de3cc: a cleanup cut short leaves rows whose files are gone,
//! and a record can then take one of them up.
//!
//! `clear_unused_blobs` (crates/store/src/blob.rs) now removes each unused
//! blob's file inside the transaction that deletes its row, before the
//! commit. If the process stops before the commit (killed, Ctrl-C on a
//! command, or the commit itself failing, which `Store::open` ignores), the
//! rows come back and the files do not. The comment says such a row "is
//! never served, and the next opening of the store removes it". But a store
//! that another process already has open, as the running server does, never
//! opens it again, and `Store::write` checks only for the row
//! (`blob_held`): a record that refers to the blob is accepted, and the
//! blob is then "here" for good with no file. Before this commit the rows
//! went first and the files after, so a cleanup cut short left stray files
//! and never a missing one, as `add_blob`'s documentation still promises.
//!
//! The cleanup runs in a second process (this test binary run again), as a
//! command run beside the server would, and is killed part way through.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{TempDir, post_with_image};
use solarpds_drisl::Cid;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{RecordWrite, Store};
use solarpds_testkit::run;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:kkkkkkkkkkkkkkkkkkkkkkkk";
const NOW: u64 = 1_800_000_000_000_000;
const BLOBS: u32 = 20_000;
const CHILD: &str = "REV6_CLEANUP_STORE";

/// Run again as the other process: opening the store is what cleans up.
#[test]
fn other_process_opens_the_store() {
    if let Ok(path) = std::env::var(CHILD) {
        let _store = Store::open(&PathBuf::from(path)).unwrap();
    }
}

fn files_in(dir: &PathBuf) -> usize {
    std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn a_cleanup_cut_short_leaves_no_row_without_its_file() {
    let dir = TempDir::new("rev6-cleanup-cut-short");
    let path = dir.file("s.db");
    // The server's store, open throughout.
    let store = Store::open(&path).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4e; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let blobs = dir.file(&format!("s.db.blobs/{DID}"));
    std::fs::create_dir_all(&blobs).unwrap();

    let mut attempt = 0;
    let (rows, files) = loop {
        attempt += 1;
        // Unused blobs taken in long ago, rows and files.
        {
            let mut conn = rusqlite::Connection::open(&path).unwrap();
            let tx = conn.transaction().unwrap();
            let mut insert = tx
                .prepare(
                    "INSERT OR REPLACE INTO blob (account, cid, mime, size, added)
                     VALUES (?1, ?2, 'image/png', 4, 0)",
                )
                .unwrap();
            for n in 0..BLOBS {
                let cid = Cid::of_raw(&n.to_le_bytes());
                std::fs::write(blobs.join(cid.to_string()), n.to_le_bytes()).unwrap();
                insert
                    .execute((account.id, cid.as_bytes().as_slice()))
                    .unwrap();
            }
            drop(insert);
            tx.commit().unwrap();
        }
        // The other process cleans up, and is killed once files start to go.
        let mut child = run::command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "other_process_opens_the_store",
                "--test-threads=1",
            ])
            .env(CHILD, &path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let began = Instant::now();
        while files_in(&blobs) as u32 >= BLOBS && began.elapsed() < Duration::from_secs(30) {}
        let _ = child.kill();
        let _ = child.wait();
        let rows: i64 = rusqlite::Connection::open(&path)
            .unwrap()
            .query_row("SELECT count(*) FROM blob", [], |row| row.get(0))
            .unwrap();
        let files = files_in(&blobs);
        // Done before the kill landed: everything is gone. Try again.
        if (rows > 0 || files > 0) || attempt == 3 {
            break (rows, files);
        }
    };
    assert!(
        rows > 0 || files > 0,
        "could not cut the cleanup short in {attempt} attempts"
    );

    // Rows whose file is gone.
    let missing: Vec<Cid> = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let mut stmt = conn.prepare("SELECT cid FROM blob").unwrap();
        let cids: Vec<Vec<u8>> = stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        cids.iter()
            .map(|bytes| Cid::from_bytes(bytes).unwrap())
            .filter(|cid| !blobs.join(cid.to_string()).exists())
            .collect()
    };
    let Some(&lost) = missing.first() else {
        // What a946f79 leaves: stray files, and no row without its file.
        return;
    };
    // The server, which opened the store before all this, takes a post
    // that shows it.
    let record = post_with_image("look", &lost, "image/png", 4);
    let written = store.write(
        DID,
        &[RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: "3kaaaaaaaaaa2",
            record: &record,
        }],
        NOW + 1,
    );
    let served = store.blob(&account, &lost).unwrap();
    assert!(
        written.is_err() || served.as_ref().is_some_and(|b| b.path.exists()),
        "after a cleanup cut short, {} of the {rows} rows left have no file ({files} files \
         left); a post showing one of them, {lost}, was accepted ({written:?}), and the \
         blob is served from {:?}, which does not exist",
        missing.len(),
        served.map(|b| b.path)
    );
}
