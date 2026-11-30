//! Builds a repo's tree again from nothing but its keys and values, and
//! compares the result with the root the original server signed.
//!
//! The export's tree was built by another implementation over the account's
//! whole history. Ours is built here in a shuffled order. If the two roots
//! are the same hash, the two implementations agree on the shape of every
//! node for this set of keys.

use crate::{Rng, mib};
use solarpds_drisl::Cid;
use solarpds_mst::{MemoryStore, Tree};
use solarpds_repo::empty_tree;
use std::time::Instant;

fn apply(tree: &mut Tree, store: &mut MemoryStore) -> Result<Cid, String> {
    let diff = tree.flush().ok_or("the tree failed")?;
    for cid in &diff.removed {
        store
            .remove(cid)
            .ok_or("a removed node was not in the store")?;
    }
    for (cid, bytes) in diff.added {
        store.put(cid, bytes);
    }
    Ok(diff.root)
}

pub fn run(leaves: &[(Vec<u8>, Cid)], want: &Cid) -> Result<(), String> {
    let mut rng = Rng(0x5eed);
    let mut order: Vec<usize> = (0..leaves.len()).collect();
    for i in (1..order.len()).rev() {
        order.swap(i, rng.below(i + 1));
    }

    // All at once, in memory.
    let started = Instant::now();
    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    for i in &order {
        let (key, value) = &leaves[*i];
        tree.insert(&mut store, key, *value)
            .map_err(|e| e.to_string())?;
    }
    let root = tree.flush().ok_or("the tree failed")?.root;
    println!(
        "rebuild              {} keys inserted in shuffled order in {:.0?}",
        leaves.len(),
        started.elapsed()
    );
    if root != *want {
        return Err(format!(
            "rebuilt root {root} differs from the signed root {want}"
        ));
    }
    println!("  one pass           root matches the signed commit");
    drop(tree);

    // The way a server does it: a commit at a time, from the stored root,
    // keeping nothing in memory in between. Batches of 1 to 200.
    let started = Instant::now();
    let mut store = MemoryStore::new();
    let mut root: Option<Cid> = None;
    let mut done = 0;
    let mut commits = 0;
    while done < order.len() {
        let batch = (1 + rng.below(200)).min(order.len() - done);
        let mut tree = root.map_or_else(Tree::empty, Tree::open);
        for i in &order[done..done + batch] {
            let (key, value) = &leaves[*i];
            tree.insert(&mut store, key, *value)
                .map_err(|e| e.to_string())?;
        }
        root = Some(apply(&mut tree, &mut store)?);
        done += batch;
        commits += 1;
    }
    let stored: usize = store.iter().map(|(_, b)| b.len()).sum();
    println!(
        "  as {commits} commits      in {:.0?}; the store ends with {} nodes, {}",
        started.elapsed(),
        store.len(),
        mib(stored)
    );
    if root != Some(*want) {
        return Err("root after committing in batches differs from the signed root".into());
    }
    println!(
        "  in batches         root matches the signed commit, and no stale node is left behind"
    );

    // Take a random half out again, and check against a tree built from
    // what is left.
    let started = Instant::now();
    let (gone, kept) = order.split_at(order.len() / 2);
    let mut done = 0;
    while done < gone.len() {
        let batch = (1 + rng.below(200)).min(gone.len() - done);
        let mut tree = root.map_or_else(Tree::empty, Tree::open);
        for i in &gone[done..done + batch] {
            let (key, value) = &leaves[*i];
            if tree.remove(&mut store, key).map_err(|e| e.to_string())? != Some(*value) {
                return Err("a delete returned the wrong value".into());
            }
        }
        root = Some(apply(&mut tree, &mut store)?);
        done += batch;
    }
    let mut fresh_store = MemoryStore::new();
    let mut fresh = Tree::empty();
    for i in kept {
        let (key, value) = &leaves[*i];
        fresh
            .insert(&mut fresh_store, key, *value)
            .map_err(|e| e.to_string())?;
    }
    let fresh_root = apply(&mut fresh, &mut fresh_store)?;
    if root != Some(fresh_root) {
        return Err(
            "after deleting half, the root differs from a tree built from the other half".into(),
        );
    }
    if store.len() != fresh_store.len() {
        return Err(format!(
            "after deleting half, the store holds {} nodes where a fresh tree has {}",
            store.len(),
            fresh_store.len()
        ));
    }
    println!(
        "  delete half        {} deleted in {:.0?}; root and node count match a tree built from the rest",
        gone.len(),
        started.elapsed()
    );

    // And the rest.
    let mut tree = root.map_or_else(Tree::empty, Tree::open);
    for i in kept {
        tree.remove(&mut store, &leaves[*i].0)
            .map_err(|e| e.to_string())?;
    }
    let root = apply(&mut tree, &mut store)?;
    if root != empty_tree().0 || store.len() != 1 {
        return Err("deleting everything did not leave the empty tree".into());
    }
    println!("  delete the rest    leaves the empty tree and nothing else");
    Ok(())
}
