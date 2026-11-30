//! Random inserts, updates and deletes, checked after every batch against a
//! plain sorted map and against a tree built from scratch.
//!
//! What must hold each time:
//! - the root equals the root of a tree built from nothing with the same
//!   contents, so history never shows in the shape;
//! - a strict walk of what is stored passes, and reads back exactly the map;
//! - the store holds exactly the nodes of the current tree, so the lists of
//!   added and removed nodes are complete and never name a live node.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{apply, build_from_scratch, key_on_layer, read_back};
use solarpds_drisl::Cid;
use solarpds_mst::{MemoryStore, Tree, get};
use solarpds_testkit::Rng;
use std::collections::BTreeMap;

fn value(rng: &mut Rng) -> Cid {
    Cid::of_drisl(&rng.next_u64().to_be_bytes())
}

/// A key whose layer is chosen on purpose. Random keys are almost all on
/// layers 0 and 1, and the interesting cases need tall trees.
fn new_key(rng: &mut Rng, counter: &mut u64, tall: bool) -> Vec<u8> {
    const PREFIXES: &[&str] = &["app.bsky.feed.post", "app.bsky.feed.like", "a", "z.z.z"];
    let prefix = PREFIXES[rng.index(PREFIXES.len())];
    let layer = if tall {
        // Roughly even across layers 0 to 4, which random hashing never gives.
        rng.below(5) as u32
    } else {
        // What hashing gives: each layer a quarter as likely as the one below.
        let mut l = 0;
        while l < 5 && rng.chance(1, 4) {
            l += 1;
        }
        l
    };
    key_on_layer(prefix, layer, counter)
}

fn check(
    tree: &mut Tree,
    store: &mut MemoryStore,
    model: &BTreeMap<Vec<u8>, Cid>,
    what: &str,
) -> Cid {
    let root = apply(tree, store);
    let (want_root, _) = build_from_scratch(model);
    assert_eq!(
        root, want_root,
        "{what}: root differs from a tree built from scratch"
    );
    let (leaves, nodes) = read_back(store, &root);
    let want: Vec<(Vec<u8>, Cid)> = model.iter().map(|(k, v)| (k.clone(), *v)).collect();
    assert_eq!(leaves, want, "{what}: contents differ from the model");
    assert_eq!(
        nodes.len(),
        store.len(),
        "{what}: the store holds nodes that are not in the tree"
    );
    root
}

fn run(seed: u64, steps: usize, tall: bool) {
    let mut rng = Rng::new(seed);
    let mut counter = seed << 20;
    let mut model: BTreeMap<Vec<u8>, Cid> = BTreeMap::new();
    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    check(&mut tree, &mut store, &model, "empty");

    let mut step = 0;
    while step < steps {
        // A batch of one to twelve changes between flushes, like a commit.
        for _ in 0..1 + rng.index(12) {
            step += 1;
            let existing = (!model.is_empty()).then(|| {
                let i = rng.index(model.len());
                model.keys().nth(i).unwrap().clone()
            });
            match (rng.below(100), existing) {
                // Delete. Weighted up once the tree is large, so it also shrinks.
                (0..=29, Some(key)) => {
                    let had = model.remove(&key);
                    assert_eq!(
                        tree.remove(&mut store, &key).unwrap(),
                        had,
                        "seed {seed} step {step}"
                    );
                }
                // Replace a value, sometimes with the same one.
                (30..=44, Some(key)) => {
                    let v = if rng.chance(1, 5) {
                        model[&key]
                    } else {
                        value(&mut rng)
                    };
                    let had = model.insert(key.clone(), v);
                    assert_eq!(
                        tree.insert(&mut store, &key, v).unwrap(),
                        had,
                        "seed {seed} step {step}"
                    );
                }
                // Delete something that is not there.
                (45..=49, _) => {
                    let key = new_key(&mut rng, &mut counter, tall);
                    assert_eq!(tree.remove(&mut store, &key).unwrap(), None);
                }
                _ => {
                    let key = new_key(&mut rng, &mut counter, tall);
                    let v = value(&mut rng);
                    model.insert(key.clone(), v);
                    assert_eq!(
                        tree.insert(&mut store, &key, v).unwrap(),
                        None,
                        "seed {seed} step {step}"
                    );
                }
            }
            // Reads through the live tree agree with the model at every step.
            if rng.chance(1, 4)
                && let Some((k, v)) = model.iter().nth(rng.index(model.len().max(1)))
            {
                assert_eq!(tree.get(&mut store, k).unwrap(), Some(*v));
            }
        }
        let root = check(
            &mut tree,
            &mut store,
            &model,
            &format!("seed {seed} step {step}"),
        );

        // Half the time, drop everything in memory and carry on from the
        // stored root, as a server does between commits.
        if rng.chance(1, 2) {
            tree = Tree::open(root);
        }
        // Cold lookups straight from the store.
        for (k, v) in model.iter().take(3) {
            assert_eq!(get(&mut store, &root, k).unwrap(), Some(*v));
        }
        assert_eq!(
            get(&mut store, &root, b"no.such.collection/key").unwrap(),
            None
        );
    }

    // Take everything out again, in random order, down to the empty tree.
    let mut keys: Vec<Vec<u8>> = model.keys().cloned().collect();
    while !keys.is_empty() {
        for _ in 0..1 + rng.index(12).min(keys.len() - 1) {
            let key = keys.swap_remove(rng.index(keys.len()));
            let had = model.remove(&key);
            assert_eq!(tree.remove(&mut store, &key).unwrap(), had);
        }
        check(
            &mut tree,
            &mut store,
            &model,
            &format!("seed {seed} draining"),
        );
    }
    assert_eq!(store.len(), 1, "an empty tree is one empty node");
}

#[test]
fn random_operations_natural_shape() {
    for seed in 1..=12 {
        run(seed, 600, false);
    }
}

#[test]
fn random_operations_tall_trees() {
    for seed in 101..=124 {
        run(seed, 300, true);
    }
}

#[test]
fn insertion_order_does_not_matter() {
    let mut rng = Rng::new(77);
    let mut counter = 0;
    for round in 0..40 {
        let mut model = BTreeMap::new();
        for _ in 0..1 + rng.index(60) {
            model.insert(
                new_key(&mut rng, &mut counter, round % 2 == 0),
                value(&mut rng),
            );
        }
        let (want, _) = build_from_scratch(&model);
        for _ in 0..4 {
            let mut items: Vec<_> = model.iter().collect();
            for i in (1..items.len()).rev() {
                items.swap(i, rng.index(i + 1));
            }
            let mut store = MemoryStore::new();
            let mut tree = Tree::empty();
            for (k, v) in items {
                tree.insert(&mut store, k, *v).unwrap();
            }
            assert_eq!(tree.flush().unwrap().root, want, "round {round}");
        }
    }
}

#[test]
fn a_change_that_is_undone_leaves_no_trace() {
    let mut rng = Rng::new(5);
    let mut counter = 0;
    let mut model = BTreeMap::new();
    let mut store = MemoryStore::new();
    let mut tree = Tree::empty();
    for _ in 0..200 {
        let (k, v) = (new_key(&mut rng, &mut counter, true), value(&mut rng));
        tree.insert(&mut store, &k, v).unwrap();
        model.insert(k, v);
    }
    let root = check(&mut tree, &mut store, &model, "setup");

    for layer in 0..5 {
        // Add a key and take it away again inside one batch.
        let key = key_on_layer("app.bsky.feed.post", layer, &mut counter);
        let mut tree = Tree::open(root);
        tree.insert(&mut store, &key, value(&mut rng)).unwrap();
        tree.remove(&mut store, &key).unwrap();
        let diff = tree.flush().unwrap();
        assert_eq!(diff.root, root, "layer {layer}");
        assert!(
            diff.added.is_empty(),
            "layer {layer}: nodes reported as new"
        );
        assert!(
            diff.removed.is_empty(),
            "layer {layer}: nodes reported as gone"
        );
    }

    // Replacing a value with itself changes nothing either.
    let (k, v) = model.iter().next().unwrap();
    let mut tree = Tree::open(root);
    assert_eq!(tree.insert(&mut store, k, *v).unwrap(), Some(*v));
    let diff = tree.flush().unwrap();
    assert!(diff.added.is_empty() && diff.removed.is_empty());
}
