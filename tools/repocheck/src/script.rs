//! Writes a script of random tree operations together with the root our tree
//! has at each checkpoint, for another implementation to run and compare.
//!
//! One operation per line:
//!
//! ```text
//! A <key> <cid>    add a key that is not there
//! U <key> <cid>    replace the value of a key that is there
//! D <key>          delete a key that is there
//! R                checkpoint: report the root
//! ```

use crate::Rng;
use solarpds_drisl::Cid;
use solarpds_mst::{MemoryStore, Tree, key_layer};
use std::fmt::Write;

/// The highest layer a key is mined for. Finding a key for layer `n` takes
/// about 4^n hashes, so this also bounds how long the script takes to write.
const TOP_MINED_LAYER: u32 = 9;

/// A key on a chosen layer. Half the keys are left to land where their hash
/// puts them, which is a layer up one time in four. The other half are mined
/// to go a layer up one time in two, so the tree comes out taller and
/// thinner than hashing alone ever makes it, with more keys several layers
/// above their neighbours. That is where the hard cases are.
///
/// Every layer still has about half as many keys as the one below, so no
/// node comes near the limit on how many keys a node may hold. An earlier
/// version spread keys evenly over six layers, which put thousands on the
/// top one and made a single node of them.
fn new_key(rng: &mut Rng, counter: &mut u64) -> String {
    const COLLECTIONS: &[&str] = &[
        "app.bsky.feed.post",
        "app.bsky.feed.like",
        "com.example.a",
        "zz.zz.zz",
    ];
    let collection = COLLECTIONS[rng.below(COLLECTIONS.len())];
    let want = (rng.below(2) == 0).then(|| {
        let mut layer = 0;
        while layer < TOP_MINED_LAYER && rng.below(2) == 0 {
            layer += 1;
        }
        layer
    });
    loop {
        *counter += 1;
        let key = format!("{collection}/{counter:011}");
        if want.is_none_or(|w| key_layer(key.as_bytes()) == w) {
            return key;
        }
    }
}

pub fn run(seed: u64, operations: usize, ops_path: &str, roots_path: &str) -> Result<(), String> {
    let mut rng = Rng(seed);
    let mut counter = seed << 32;
    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    let mut keys: Vec<String> = Vec::new();
    let mut ops = String::new();
    let mut roots = String::new();
    let record = |rng: &mut Rng| Cid::of_drisl(&rng.next_u64().to_be_bytes());

    let mut done = 0;
    // Grow for the first two thirds, then shrink back to nothing, so deletes
    // are exercised as hard as inserts.
    while done < operations || !keys.is_empty() {
        let shrinking = done >= operations * 2 / 3;
        for _ in 0..1 + rng.below(12) {
            let roll = rng.below(100);
            let delete_below = if shrinking { 75 } else { 25 };
            if !keys.is_empty() && roll < delete_below {
                let key = keys.swap_remove(rng.below(keys.len()));
                tree.remove(&mut store, key.as_bytes())
                    .map_err(|e| e.to_string())?
                    .ok_or("lost a key")?;
                let _ = writeln!(ops, "D {key}");
            } else if !keys.is_empty() && roll < delete_below + 10 {
                let key = &keys[rng.below(keys.len())];
                let cid = record(&mut rng);
                tree.insert(&mut store, key.as_bytes(), cid)
                    .map_err(|e| e.to_string())?;
                let _ = writeln!(ops, "U {key} {cid}");
            } else if done < operations {
                let (key, cid) = (new_key(&mut rng, &mut counter), record(&mut rng));
                tree.insert(&mut store, key.as_bytes(), cid)
                    .map_err(|e| e.to_string())?;
                let _ = writeln!(ops, "A {key} {cid}");
                keys.push(key);
            }
            done += 1;
        }
        let diff = tree.flush().ok_or("the tree failed")?;
        for cid in &diff.removed {
            store.remove(cid);
        }
        for (cid, bytes) in diff.added {
            store.put(cid, bytes);
        }
        // Half the time carry on from storage, as a server does.
        if rng.below(2) == 0 {
            tree = Tree::open(diff.root);
        }
        ops.push_str("R\n");
        let _ = writeln!(roots, "{}", diff.root);
    }
    std::fs::write(ops_path, &ops).map_err(|e| format!("{ops_path}: {e}"))?;
    std::fs::write(roots_path, &roots).map_err(|e| format!("{roots_path}: {e}"))?;
    println!(
        "wrote {} operations and {} checkpoints",
        ops.lines().count() - roots.lines().count(),
        roots.lines().count()
    );
    Ok(())
}
