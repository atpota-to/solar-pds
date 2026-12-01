//! Review of step 3: a record can never refer to a blob that is new.
//!
//! `Store::add_blob` takes a blob only if some record already refers to it
//! (`BlobError::NotReferenced`), and `Store::write` takes a record only if
//! every blob it refers to is already held (`WriteError::BlobNotFound`).
//! So the owner can never post an image that is not already in the repo:
//! whichever goes first, blob or record, is refused.
//!
//! Changed from the reviewer's: a blob for a record not yet written is
//! taken in with `Store::upload_blob`, which needs its MIME type; the
//! reviewer's test called `add_blob`, which stays as it was for the blobs
//! of an imported repo.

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

const DID: &str = "did:plc:nnnnnnnnnnnnnnnnnnnnnnnn";
const START: u64 = 1_800_000_000_000_000;

#[test]
fn a_post_with_a_new_image_can_be_made() {
    let dir = TempDir::new("review3-new-blob");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x44; 32]).unwrap();
    store.create_account(DID, &key, START).unwrap();
    let account = store.account(DID).unwrap().unwrap();

    let image = b"\x89PNG\r\n\x1a\na new picture".to_vec();
    let cid = Cid::of_raw(&image);
    let record = post_with_image("look", &cid, "image/png", image.len());
    let write = [RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "3kpicture2222",
        record: &record,
    }];

    // The blob first, as a client uploads it, then the record.
    let blob_first = store.upload_blob(&account, &mut &image[..], "image/png", START);
    let record_after = blob_first
        .as_ref()
        .ok()
        .map(|_| store.write(DID, &write, START + 1_000));
    // Or the record first, then the blob.
    let (record_first, blob_after) = if blob_first.is_err() {
        let r = store.write(DID, &write, START + 2_000);
        let account = store.account(DID).unwrap().unwrap();
        let b = r
            .as_ref()
            .ok()
            .map(|_| store.add_blob(&account, &mut &image[..]));
        (Some(r), b)
    } else {
        (None, None)
    };

    let account = store.account(DID).unwrap().unwrap();
    let posted = store
        .record(&account, "app.bsky.feed.post", "3kpicture2222")
        .unwrap()
        .is_some();
    let held = store.blob(&account, &cid).unwrap().is_some();
    assert!(
        posted && held,
        "neither order works.\n blob first: {:?}\n  then record: {:?}\n record first: {:?}\n  then blob: {:?}",
        blob_first.as_ref().map(|_| ()).map_err(|e| e.to_string()),
        record_after.map(|r| r.map(|_| ()).map_err(|e| e.to_string())),
        record_first.map(|r| r.map(|_| ()).map_err(|e| e.to_string())),
        blob_after.map(|r| r.map(|_| ()).map_err(|e| e.to_string())),
    );
}
