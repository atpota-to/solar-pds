//! Writes a made-up repo as a CAR file, the same every time for the same
//! size, so the checks and measurements can run without a network.
//!
//! The result goes through the same strict checks as an export from any
//! other server, which makes it a test of what the core writes as well as of
//! what it reads.

use crate::Rng;
use solarpds_drisl::{Cid, Encoder};
use solarpds_mst::{MemoryStore, Tree};
use solarpds_repo::{Commit, Curve, SigningKey, write_block, write_header};
use solarpds_syntax::Tid;

/// A record shaped like a small post.
fn record(rng: &mut Rng, collection: &str, n: usize) -> Vec<u8> {
    let mut out = Vec::new();
    // The number makes every record different, as real ones are.
    let mut text = format!("record {n} ");
    for i in 0..10 + rng.below(180) {
        text.push(char::from(b'a' + ((n + i) % 26) as u8));
    }
    // Keys in canonical order: shorter first, then byte by byte.
    Encoder::new(&mut out)
        .map(3)
        .text("text")
        .text(&text)
        .text("$type")
        .text(collection)
        .text("createdAt")
        .text("2026-01-01T00:00:00.000Z");
    out
}

pub fn run(records: usize, path: &str) -> Result<(), String> {
    const COLLECTIONS: &[(&str, usize)] = &[
        ("app.bsky.feed.like", 50),
        ("app.bsky.feed.post", 25),
        ("app.bsky.feed.repost", 12),
        ("app.bsky.graph.follow", 12),
    ];
    let mut rng = Rng(records as u64);
    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    let mut blocks: Vec<(Cid, Vec<u8>)> = Vec::with_capacity(records);
    let mut clock = 1_700_000_000_000_000u64;
    for n in 0..records {
        let mut pick = rng.below(99);
        let collection = COLLECTIONS
            .iter()
            .find(|(_, weight)| {
                if pick < *weight {
                    true
                } else {
                    pick -= weight;
                    false
                }
            })
            .map_or("app.bsky.feed.like", |(name, _)| name);
        clock += 1 + rng.below(90_000_000) as u64;
        let rkey = Tid::from_parts(clock, 0).ok_or("timestamp out of range")?;
        let bytes = record(&mut rng, collection, n);
        let cid = Cid::of_drisl(&bytes);
        tree.insert(&mut store, format!("{collection}/{rkey}").as_bytes(), cid)
            .map_err(|e| e.to_string())?;
        blocks.push((cid, bytes));
    }
    let profile = record(&mut rng, "app.bsky.actor.profile", 0);
    let profile_cid = Cid::of_drisl(&profile);
    tree.insert(&mut store, b"app.bsky.actor.profile/self", profile_cid)
        .map_err(|e| e.to_string())?;
    blocks.push((profile_cid, profile));
    let diff = tree.flush().ok_or("the tree failed")?;

    let key = SigningKey::from_bytes(Curve::K256, &[0x42; 32]).map_err(|e| e.to_string())?;
    let rev = Tid::from_parts(clock + 1, 0).ok_or("timestamp out of range")?;
    let commit = Commit::sign(
        "did:plc:synthetic2222222222222222",
        rev,
        diff.root,
        None,
        &key,
    );
    let mut commit_bytes = Vec::new();
    commit.encode(&mut commit_bytes);
    let commit_cid = Cid::of_drisl(&commit_bytes);

    let mut car = Vec::new();
    write_header(&mut car, &commit_cid);
    write_block(&mut car, &commit_cid, &commit_bytes);
    for (cid, bytes) in diff.added.iter().chain(blocks.iter()) {
        write_block(&mut car, cid, bytes);
    }
    std::fs::write(path, &car).map_err(|e| format!("{path}: {e}"))?;
    println!("wrote {path}: {} records, {} bytes", records + 1, car.len());
    println!("key {}", key.public().to_multikey());
    Ok(())
}
