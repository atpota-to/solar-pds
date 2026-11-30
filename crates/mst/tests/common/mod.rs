//! Shared by the tree tests.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::Cid;
use solarpds_mst::{Entry, MemoryStore, Node, Tree, Visit, WalkOptions, key_layer, walk};
use std::collections::{BTreeMap, BTreeSet};

/// Builds the tree for `map` from nothing, by the definition in the spec and
/// without using any of the insert or delete code: the keys on the top layer
/// go in the root, and each gap between them is built the same way one layer
/// down. Returns the root's CID and every node.
///
/// This is the oracle the incremental code is compared with.
pub fn build_from_scratch(map: &BTreeMap<Vec<u8>, Cid>) -> (Cid, MemoryStore) {
    let mut store = MemoryStore::new();
    let items: Vec<(&[u8], Cid, u32)> = map
        .iter()
        .map(|(k, v)| (k.as_slice(), *v, key_layer(k)))
        .collect();
    let top = items.iter().map(|i| i.2).max().unwrap_or(0);
    let root =
        build_layer(&items, top, &mut store).unwrap_or_else(|| put(&Node::default(), &mut store));
    (root, store)
}

fn put(node: &Node, store: &mut MemoryStore) -> Cid {
    let mut buf = Vec::new();
    let cid = node.encode_with_cid(&mut buf);
    store.put(cid, buf);
    cid
}

fn build_gap(items: &[(&[u8], Cid, u32)], layer: u32, store: &mut MemoryStore) -> Option<Cid> {
    if items.is_empty() {
        return None;
    }
    assert!(layer > 0, "keys left over below layer zero");
    build_layer(items, layer - 1, store)
}

fn build_layer(items: &[(&[u8], Cid, u32)], layer: u32, store: &mut MemoryStore) -> Option<Cid> {
    if items.is_empty() {
        return None;
    }
    let mut node = Node::default();
    let mut gap_start = 0;
    for (i, (key, value, key_layer)) in items.iter().enumerate() {
        assert!(*key_layer <= layer, "key above the layer being built");
        if *key_layer == layer {
            let gap = build_gap(&items[gap_start..i], layer, store);
            match node.entries.last_mut() {
                Some(prev) => prev.right = gap,
                None => node.left = gap,
            }
            node.entries.push(Entry {
                key: key.to_vec(),
                value: *value,
                right: None,
            });
            gap_start = i + 1;
        }
    }
    let gap = build_gap(&items[gap_start..], layer, store);
    match node.entries.last_mut() {
        Some(prev) => prev.right = gap,
        None => node.left = gap,
    }
    Some(put(&node, store))
}

/// Walks the stored tree with every check on, and returns its keys and
/// values in order and the CIDs of its nodes.
pub fn read_back(store: &mut MemoryStore, root: &Cid) -> (Vec<(Vec<u8>, Cid)>, BTreeSet<Cid>) {
    let mut leaves = Vec::new();
    let mut nodes = BTreeSet::new();
    walk(store, root, WalkOptions::default(), |v| {
        match v {
            Visit::Node {
                cid, bytes, node, ..
            } => {
                assert!(nodes.insert(*cid), "node {cid} appears twice");
                // Every stored node must encode back to its own bytes.
                let mut again = Vec::new();
                node.encode(&mut again);
                assert_eq!(again, bytes, "node {cid} does not re-encode to itself");
            }
            Visit::Leaf { key, value } => leaves.push((key.to_vec(), *value)),
        }
        true
    })
    .unwrap_or_else(|e| panic!("stored tree is not valid: {e}"));
    (leaves, nodes)
}

/// Writes what a flush added and removed into `store`, and returns the root.
pub fn apply(tree: &mut Tree, store: &mut MemoryStore) -> Cid {
    let diff = tree.flush().expect("tree has not failed");
    for cid in &diff.removed {
        assert!(
            store.remove(cid).is_some(),
            "removed node {cid} was not in the store"
        );
    }
    for (cid, bytes) in diff.added {
        assert!(cid.matches(&bytes), "added node does not match its CID");
        assert!(
            !store.contains(&cid),
            "added node {cid} was already in the store"
        );
        store.put(cid, bytes);
    }
    diff.root
}

/// Finds a key with the given prefix that lands on exactly `layer`.
pub fn key_on_layer(prefix: &str, layer: u32, counter: &mut u64) -> Vec<u8> {
    loop {
        *counter += 1;
        let key = format!("{prefix}/{counter:010}").into_bytes();
        if key_layer(&key) == layer {
            return key;
        }
    }
}
