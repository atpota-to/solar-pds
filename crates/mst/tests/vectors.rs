//! The official tree vectors.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{apply, build_from_scratch, read_back};
use solarpds_drisl::Cid;
use solarpds_mst::{MemoryStore, Tree, common_prefix_len, key_layer};
use solarpds_testkit::{read_json_vector, read_vector};
use std::collections::BTreeMap;

#[test]
fn key_heights() {
    let cases = read_json_vector("mst/key_heights.json");
    for case in cases.as_array().unwrap() {
        let key = case["key"].as_str().unwrap();
        assert_eq!(
            u64::from(key_layer(key.as_bytes())),
            case["height"].as_u64().unwrap(),
            "{key:?}"
        );
    }
}

#[test]
fn common_prefix() {
    let cases = read_json_vector("mst/common_prefix.json");
    for case in cases.as_array().unwrap() {
        let (left, right) = (
            case["left"].as_str().unwrap(),
            case["right"].as_str().unwrap(),
        );
        let want = case["len"].as_u64().unwrap() as usize;
        assert_eq!(
            common_prefix_len(left.as_bytes(), right.as_bytes()),
            want,
            "{left:?} {right:?}"
        );
    }
}

#[test]
fn example_keys_are_on_the_layer_their_name_says() {
    // Each key looks like "A0/374913": a letter, then the layer it was mined for.
    let text = read_vector("mst/example_keys.txt");
    let keys: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(keys.len(), 26 * 6);
    for key in keys {
        let want = key.as_bytes()[1] - b'0';
        assert_eq!(key_layer(key.as_bytes()), u32::from(want), "{key}");
    }
}

/// The commit fixtures give a set of keys, the root that set must hash to,
/// some keys to add and delete, and the root afterwards. They were produced
/// by another implementation, so they check the tree's shape end to end.
#[test]
fn commit_fixture_roots() {
    let fixtures = read_json_vector("firehose/commit-proof-fixtures.json");
    let fixtures = fixtures.as_array().unwrap();
    assert_eq!(fixtures.len(), 6);
    for f in fixtures {
        let name = f["comment"].as_str().unwrap();
        let value = Cid::parse(f["leafValue"].as_str().unwrap()).unwrap();
        let strings = |field: &str| -> Vec<&str> {
            f[field]
                .as_array()
                .unwrap()
                .iter()
                .map(|k| k.as_str().unwrap())
                .collect()
        };
        let before = Cid::parse(f["rootBeforeCommit"].as_str().unwrap()).unwrap();
        let after = Cid::parse(f["rootAfterCommit"].as_str().unwrap()).unwrap();

        let mut model: BTreeMap<Vec<u8>, Cid> = BTreeMap::new();
        let mut store = MemoryStore::new();
        let mut tree = Tree::empty();
        for key in strings("keys") {
            assert_eq!(
                tree.insert(&mut store, key.as_bytes(), value).unwrap(),
                None
            );
            model.insert(key.as_bytes().to_vec(), value);
        }
        let root = apply(&mut tree, &mut store);
        assert_eq!(root, before, "{name}: root before the commit");
        assert_eq!(
            build_from_scratch(&model).0,
            before,
            "{name}: from scratch, before"
        );

        for key in strings("adds") {
            assert_eq!(
                tree.insert(&mut store, key.as_bytes(), value).unwrap(),
                None
            );
            model.insert(key.as_bytes().to_vec(), value);
        }
        for key in strings("dels") {
            assert_eq!(
                tree.remove(&mut store, key.as_bytes()).unwrap(),
                Some(value)
            );
            model.remove(key.as_bytes());
        }
        let root = apply(&mut tree, &mut store);
        assert_eq!(root, after, "{name}: root after the commit");
        assert_eq!(
            build_from_scratch(&model).0,
            after,
            "{name}: from scratch, after"
        );

        // What is stored is exactly the new tree: nothing missing, nothing left over.
        let (leaves, nodes) = read_back(&mut store, &root);
        assert_eq!(leaves.len(), model.len(), "{name}");
        assert_eq!(
            nodes.len(),
            store.len(),
            "{name}: stale nodes left in the store"
        );

        // The same commit applied to a tree opened cold from the old root.
        let mut cold = Tree::open(before);
        let (_, mut cold_store) = build_from_scratch(
            &strings("keys")
                .iter()
                .map(|k| (k.as_bytes().to_vec(), value))
                .collect(),
        );
        for key in strings("dels") {
            assert_eq!(
                cold.remove(&mut cold_store, key.as_bytes()).unwrap(),
                Some(value)
            );
        }
        for key in strings("adds") {
            assert_eq!(
                cold.insert(&mut cold_store, key.as_bytes(), value).unwrap(),
                None
            );
        }
        assert_eq!(
            apply(&mut cold, &mut cold_store),
            after,
            "{name}: cold, deletes first"
        );
    }
}
