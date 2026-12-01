//! Shared by the store tests: a made-up repo, and somewhere to put a store.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::{Cid, Encoder};
use solarpds_mst::{MemoryStore, Tree};
use solarpds_repo::{Commit, Curve, SigningKey, write_block, write_header};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A directory that is removed when the test ends.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(name: &str) -> TempDir {
        let dir =
            std::env::temp_dir().join(format!("solarpds-store-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A repo built in memory, in pieces, so a test can put it together wrongly.
pub struct Repo {
    pub did: String,
    pub key: SigningKey,
    pub commit: Commit,
    pub commit_cid: Cid,
    pub commit_bytes: Vec<u8>,
    /// Tree nodes, root last.
    pub nodes: Vec<(Cid, Vec<u8>)>,
    /// Path to record.
    pub records: BTreeMap<String, (Cid, Vec<u8>)>,
}

pub fn record_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    Encoder::new(&mut out)
        .map(2)
        .text("text")
        .text(text)
        .text("$type")
        .text("app.bsky.feed.post");
    out
}

pub fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x11; 32]).unwrap()
}

impl Repo {
    /// `count` records spread over a few collections.
    pub fn build(did: &str, count: usize, seed: u64) -> Repo {
        const COLLECTIONS: &[&str] = &[
            "app.bsky.feed.like",
            "app.bsky.feed.post",
            "app.bsky.graph.follow",
        ];
        let mut rng = Rng::new(seed);
        let mut records = BTreeMap::new();
        let mut clock = 1_700_000_000_000_000u64;
        for n in 0..count {
            clock += 1 + rng.below(1_000_000);
            let rkey = Tid::from_parts(clock, 0).unwrap();
            let collection = COLLECTIONS[rng.index(COLLECTIONS.len())];
            let bytes = record_bytes(&format!("record {n} of {seed}"));
            records.insert(
                format!("{collection}/{rkey}"),
                (Cid::of_drisl(&bytes), bytes),
            );
        }
        let profile = record_bytes("profile");
        records.insert(
            "app.bsky.actor.profile/self".into(),
            (Cid::of_drisl(&profile), profile),
        );
        Repo::from_records(did, records, Tid::from_parts(clock + 1, 0).unwrap())
    }

    pub fn from_records(did: &str, records: BTreeMap<String, (Cid, Vec<u8>)>, rev: Tid) -> Repo {
        let mut store = MemoryStore::new();
        let mut tree = Tree::empty();
        for (path, (cid, _)) in &records {
            tree.insert(&mut store, path.as_bytes(), *cid).unwrap();
        }
        let diff = tree.flush().unwrap();
        let key = key();
        let commit = Commit::sign(did, rev, diff.root, None, &key);
        let mut commit_bytes = Vec::new();
        commit.encode(&mut commit_bytes);
        Repo {
            did: did.to_owned(),
            key,
            commit_cid: Cid::of_drisl(&commit_bytes),
            commit,
            commit_bytes,
            nodes: diff.added,
            records,
        }
    }

    /// Every block of the repo: the commit, then nodes, then records.
    pub fn blocks(&self) -> Vec<(Cid, Vec<u8>)> {
        let mut out = vec![(self.commit_cid, self.commit_bytes.clone())];
        out.extend(self.nodes.iter().cloned());
        out.extend(self.records.values().cloned());
        out
    }

    pub fn car(&self) -> Vec<u8> {
        car_of(&self.commit_cid, &self.blocks())
    }
}

pub fn car_of(root: &Cid, blocks: &[(Cid, Vec<u8>)]) -> Vec<u8> {
    let mut car = Vec::new();
    write_header(&mut car, root);
    for (cid, bytes) in blocks {
        assert!(write_block(&mut car, cid, bytes));
    }
    car
}

/// A post that shows one image, referred to the way the Bluesky app does.
pub fn post_with_image(text: &str, blob: &Cid, mime: &str, size: usize) -> Vec<u8> {
    let quote = |s: &str| {
        let mut out = Vec::new();
        solarpds_drisl::json_string(s, &mut out);
        String::from_utf8(out).unwrap()
    };
    let (text, mime) = (quote(text), quote(mime));
    let json = format!(
        r#"{{"$type":"app.bsky.feed.post","text":{text},"createdAt":"2026-01-01T00:00:00.000Z",
            "embed":{{"$type":"app.bsky.embed.images","images":[{{"alt":"",
            "image":{{"$type":"blob","ref":{{"$link":"{blob}"}},"mimeType":{mime},"size":{size}}}}}]}}}}"#
    );
    let mut out = Vec::new();
    assert!(
        solarpds_drisl::from_json(json.as_bytes())
            .unwrap()
            .encode(&mut out)
    );
    out
}

impl Repo {
    /// `count` ordinary records, and a post for each blob that shows it. The
    /// posts' keys are `blob0`, `blob1` and so on, in the order given.
    pub fn build_with_blobs(did: &str, count: usize, seed: u64, blobs: &[(Vec<u8>, &str)]) -> Repo {
        let plain = Repo::build(did, count, seed);
        let mut records = plain.records;
        for (n, (bytes, mime)) in blobs.iter().enumerate() {
            let post =
                post_with_image(&format!("blob {n}"), &Cid::of_raw(bytes), mime, bytes.len());
            records.insert(
                format!("app.bsky.feed.post/blob{n}"),
                (Cid::of_drisl(&post), post),
            );
        }
        Repo::from_records(did, records, plain.commit.rev)
    }
}
