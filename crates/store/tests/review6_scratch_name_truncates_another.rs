//! Review of 31de3cc: taking a blob in empties another process's scratch
//! file when their names meet, and that process then keeps a damaged blob.
//!
//! `take_in` (crates/store/src/blob.rs) names its scratch file
//! `.incoming-<pid>-<counter>`, with a counter that starts at 0 in every
//! process, and opens it with `File::create`, which truncates a file that
//! is already there, before it takes the lock. Two processes with the same
//! process number meet: `clear_stale` says as much ("processes in other
//! containers too, whatever their process numbers"), and two `solarpds
//! blobs` commands run with `docker run` are each process 1. The second
//! empties the first's file under its lock, then waits for the lock; the
//! first goes on writing past the hole, hashes what it read rather than
//! what is on disk, and renames the file into place under its CID. The
//! loop added in this commit (lock, check the name, up to four tries) does
//! not help: the damage is done by the `create` before the lock.
//!
//! Here this process plays both: the test holds a scratch file locked under
//! the name this process's first take-in will use, as the other process
//! would, and the store takes a blob in.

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
use std::fs::File;
use std::io::Write;
use std::time::Duration;

const DID: &str = "did:plc:iiiiiiiiiiiiiiiiiiiiiiii";
const NOW: u64 = 1_800_000_000_000_000;

#[test]
fn taking_a_blob_in_leaves_another_scratch_file_alone() {
    let dir = TempDir::new("rev6-scratch-collision");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x4f; 32]).unwrap();
    store.create_account(DID, &key, NOW).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let blobs = dir.file(&format!("s.db.blobs/{DID}"));
    std::fs::create_dir_all(&blobs).unwrap();

    // The other process, part way through its own blob: 64 KiB written,
    // the file locked.
    let theirs = blobs.join(format!(".incoming-{}-0", std::process::id()));
    let mut file = File::create(&theirs).unwrap();
    file.lock().unwrap();
    file.write_all(&[0xaa; 64 * 1024]).unwrap();

    // This process takes a blob in.
    let taking = std::thread::spawn(move || {
        let image = b"\x89PNG mine".to_vec();
        store
            .upload_blob(&account, &mut &image[..], "image/png", NOW)
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    std::thread::sleep(Duration::from_millis(300));
    let left = file.metadata().unwrap().len();
    // The other process goes on, and finishes.
    file.write_all(&[0xbb; 1024]).unwrap();
    let on_disk = std::fs::read(&theirs).unwrap();
    drop(file);
    let mine = taking.join().unwrap();
    assert_eq!(
        left,
        64 * 1024,
        "while another process held its scratch file locked, taking a blob in here cut it \
         to {left} bytes; that process's file now starts with {} zero bytes where its data \
         was (this take-in: {mine:?})",
        on_disk.iter().take_while(|b| **b == 0).count()
    );
}
