//! Review: a blob's directory is named by the account's DID, and a file
//! name on Linux file systems is at most 255 bytes. The store takes DIDs of
//! up to 2,048 bytes, and a did:web for a hostname of 248 to 253 characters
//! (a valid hostname, and a valid atproto DID) is longer than 255, so such
//! an account's repo is imported but none of its blobs can be taken in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir};
use solarpds_store::{ImportOptions, Store};

#[test]
fn an_account_with_a_long_did_web_can_take_in_its_blobs() {
    // A hostname of 253 characters, made
    // of labels no longer than 63, as DNS requires.
    let host = format!(
        "{}.{}.{}.{}.com",
        "a".repeat(62),
        "b".repeat(62),
        "c".repeat(62),
        "d".repeat(60)
    );
    assert_eq!(host.len(), 253);
    let did = format!("did:web:{host}");
    assert!(solarpds_syntax::Did::new(&did).is_ok());
    let bytes = b"\x89PNG an image".to_vec();
    let repo = Repo::build_with_blobs(&did, 3, 4, &[(bytes.clone(), "image/png")]);

    let dir = TempDir::new("review-long-did");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let account = store.account(&did).unwrap().unwrap();
    let added = store.add_blob(&account, &mut &bytes[..]);
    assert!(
        added.is_ok(),
        "{did} ({} bytes): {:?}",
        did.len(),
        added.err()
    );
}
