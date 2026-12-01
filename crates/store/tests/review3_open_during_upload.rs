//! Review of step 3: opening the store breaks a blob upload in progress in
//! another process.
//!
//! `Store::open` now calls `blob::clear_stale`, which deletes every
//! `.incoming-*` file in every account's blob directory, whoever is writing
//! it. Its comment says the other process's open file "stays usable", and
//! it does for writing, but `add_blob` ends by renaming that file into
//! place, and the name is gone: the upload fails. Every `solarpds write`,
//! `solarpds record`, `solarpds accounts`... opens the store, so any command
//! run while `solarpds blobs` is taking in a video makes it fail.
//!
//! Here the "other process" is a second `Store::open` on the same file,
//! made while the first is half way through reading the blob.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir};
use solarpds_store::{ImportOptions, Store};
use std::io::Read;
use std::path::PathBuf;

const DID: &str = "did:plc:oooooooooooooooooooooooo";

/// Gives the blob in two halves, and between them opens the store again,
/// as another command would.
struct Interrupted {
    bytes: Vec<u8>,
    at: usize,
    store: PathBuf,
    opened: bool,
}

impl Read for Interrupted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let half = self.bytes.len() / 2;
        if self.at == half && !self.opened {
            self.opened = true;
            drop(Store::open_existing(&self.store).unwrap());
        }
        let end = if self.at < half {
            half
        } else {
            self.bytes.len()
        };
        let n = buf.len().min(end - self.at);
        buf[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[test]
fn another_command_opening_the_store_does_not_break_an_upload() {
    let dir = TempDir::new("review3-open-during-upload");
    let video = vec![0x5au8; 300_000];
    let repo = Repo::build_with_blobs(DID, 20, 3, &[(video.clone(), "video/mp4")]);
    let path = dir.file("s.db");
    let mut store = Store::open(&path).unwrap();
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();

    let mut input = Interrupted {
        bytes: video,
        at: 0,
        store: path.clone(),
        opened: false,
    };
    let added = store.add_blob(&account, &mut input);
    assert!(input.opened);
    assert!(
        added.is_ok(),
        "the upload failed because another command opened the store: {:?}",
        added.err().map(|e| e.to_string())
    );
}
