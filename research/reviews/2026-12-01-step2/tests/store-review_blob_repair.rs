//! Review: `add_blob` says a blob is `AlreadyHere` when the store has its
//! row and a file of that name exists, without looking at the file. A file
//! that was cut short or damaged on disk is never put right by taking the
//! blob in again: `solarpds blobs` prints "was already here" and getBlob
//! goes on sending a body shorter than its Content-Length.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir};
use solarpds_drisl::Cid;
use solarpds_store::{BlobAdded, ImportOptions, Store};

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn taking_a_blob_in_again_repairs_a_damaged_file() {
    let dir = TempDir::new("review-blob-repair");
    let bytes = vec![0x5au8; 300_000];
    let repo = Repo::build_with_blobs(DID, 5, 9, &[(bytes.clone(), "image/jpeg")]);
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let BlobAdded::Added(info) = store.add_blob(&account, &mut &bytes[..]).unwrap() else {
        panic!("not added");
    };
    assert_eq!(info.cid, Cid::of_raw(&bytes));

    // The file is cut short on disk (a bad SD card, a careless copy).
    std::fs::write(&info.path, &bytes[..1000]).unwrap();

    // The owner takes the blob in again, as the recovery would be.
    let again = store.add_blob(&account, &mut &bytes[..]).unwrap();
    println!("taken in again: {again:?}");
    let on_disk = std::fs::read(&info.path).unwrap();
    assert_eq!(
        on_disk.len(),
        bytes.len(),
        "the file is still {} bytes and the store says {}",
        on_disk.len(),
        store.blob(&account, &info.cid).unwrap().unwrap().size
    );
}
