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

/// The same fixtures also list the nodes a commit must carry. That is the
/// set `covering_proof` gives for each changed key, taken from the tree after
/// the change.
#[test]
fn commit_fixture_proof_blocks() {
    use solarpds_mst::covering_proof;
    use std::collections::BTreeSet;

    let fixtures = read_json_vector("firehose/commit-proof-fixtures.json");
    for f in fixtures.as_array().unwrap() {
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
        let mut store = MemoryStore::new();
        let mut tree = Tree::empty();
        for key in strings("keys") {
            tree.insert(&mut store, key.as_bytes(), value).unwrap();
        }
        apply(&mut tree, &mut store);
        for key in strings("adds") {
            tree.insert(&mut store, key.as_bytes(), value).unwrap();
        }
        for key in strings("dels") {
            tree.remove(&mut store, key.as_bytes()).unwrap();
        }
        // Keep the old nodes around: the proof is read from the new tree,
        // which shares most of them.
        let diff = tree.flush().unwrap();
        for (cid, bytes) in diff.added {
            store.put(cid, bytes);
        }

        let mut proof = Vec::new();
        for key in strings("adds").into_iter().chain(strings("dels")) {
            covering_proof(&mut store, &diff.root, key.as_bytes(), &mut proof).unwrap();
        }
        let ours: BTreeSet<String> = proof.iter().map(Cid::to_string).collect();
        assert_eq!(ours.len(), proof.len(), "{name}: a node listed twice");
        let theirs: BTreeSet<String> = strings("blocksInProof")
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(ours, theirs, "{name}");
    }
}

#[test]
fn covering_proof_shapes() {
    use solarpds_mst::{Error, covering_proof};
    let mut n = 0;
    let a0 = common::key_on_layer("a", 0, &mut n);
    let b0 = common::key_on_layer("b", 0, &mut n);
    let m1 = common::key_on_layer("m", 1, &mut n);
    let y0 = common::key_on_layer("y", 0, &mut n);
    let z0 = common::key_on_layer("z", 0, &mut n);
    let value = Cid::of_drisl(b"v");

    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    for key in [&a0, &b0, &m1, &y0, &z0] {
        tree.insert(&mut store, key, value).unwrap();
    }
    let root = apply(&mut tree, &mut store);
    // Three nodes: the root with m1, a left leaf with a0 and b0, a right leaf
    // with y0 and z0.
    assert_eq!(store.len(), 3);
    let proof = |store: &mut MemoryStore, key: &[u8]| {
        let mut out = Vec::new();
        covering_proof(store, &root, key, &mut out).unwrap();
        out
    };
    // A key in the root has neighbours in both leaves: all three nodes.
    assert_eq!(proof(&mut store, &m1).len(), 3);
    assert_eq!(proof(&mut store, &m1)[0], root);
    // A key in a leaf needs the root and that leaf, and not the other leaf.
    assert_eq!(proof(&mut store, &a0).len(), 2);
    assert_eq!(proof(&mut store, &z0).len(), 2);
    assert_ne!(proof(&mut store, &a0)[1], proof(&mut store, &z0)[1]);
    // A key that is absent needs the nodes on the way to where it would be.
    let absent = common::key_on_layer("c", 0, &mut n);
    assert_eq!(proof(&mut store, &absent), proof(&mut store, &a0));
    // Asking twice into the same list adds nothing.
    let mut twice = Vec::new();
    covering_proof(&mut store, &root, &m1, &mut twice).unwrap();
    covering_proof(&mut store, &root, &m1, &mut twice).unwrap();
    assert_eq!(twice.len(), 3);
    // A node that is not there is an error, not a shorter proof.
    let leaf = proof(&mut store, &a0)[1];
    store.remove(&leaf);
    let mut out = Vec::new();
    assert_eq!(
        covering_proof(&mut store, &root, &m1, &mut out),
        Err(Error::MissingNode(leaf))
    );
    assert_eq!(
        covering_proof(&mut store, &root, &a0, &mut out),
        Err(Error::MissingNode(leaf))
    );
}

#[test]
fn stores() {
    use solarpds_mst::{BlockStore, Recorder};
    let (a, b) = (Cid::of_drisl(b"a"), Cid::of_drisl(b"b"));
    let mut store = MemoryStore::new();
    assert!(store.is_empty());
    assert_eq!(store.len(), 0);
    store.put(a, b"a".to_vec());
    assert!(!store.is_empty() && store.contains(&a) && !store.contains(&b));
    assert_eq!(store.bytes(&a), Some(&b"a"[..]));
    assert_eq!(store.bytes(&b), None);

    // Reading replaces what the buffer held, found or not.
    let mut buf = b"old".to_vec();
    assert_eq!(store.get(&a, &mut buf), Ok(true));
    assert_eq!(buf, b"a");
    assert_eq!(store.get(&b, &mut buf), Ok(false));
    assert!(buf.is_empty());

    // A recorder notes each block it found, once, in the order first read.
    store.put(b, b"b".to_vec());
    let missing = Cid::of_drisl(b"missing");
    let mut recorder = Recorder::new(&mut store);
    for cid in [&b, &missing, &a, &b] {
        let found = recorder.get(cid, &mut buf).unwrap();
        assert_eq!(found, *cid != missing);
    }
    assert_eq!(buf, b"b");
    assert_eq!(recorder.seen(), &[b, a]);
    assert_eq!(recorder.into_seen(), vec![b, a]);
    assert_eq!(store.remove(&a), Some(b"a".to_vec()));
    assert_eq!(store.remove(&a), None);
    assert_eq!(store.iter().count(), 1);
}
