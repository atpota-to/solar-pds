//! Batches of writes, and the reverse check a relay runs on them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::Cid;
use solarpds_mst::{Error as TreeError, MemoryStore, covering_proof, key_layer};
use solarpds_repo::{
    MAX_OPS, RepoOp, TreeChange, Write, WriteError, apply_writes, empty_tree, invert,
};
use solarpds_testkit::{Rng, read_json_vector};
use std::collections::{BTreeMap, BTreeSet};

/// Stores what a change added and deletes what it removed.
fn commit(store: &mut MemoryStore, change: &TreeChange) {
    for cid in &change.removed {
        assert!(store.remove(cid).is_some(), "removed node was not stored");
    }
    for (cid, bytes) in &change.added {
        store.put(*cid, bytes.clone());
    }
}

/// The blocks a commit event would carry for this change: the new nodes and
/// the unchanged ones needed to undo it. Nothing else.
fn event_blocks(store: &MemoryStore, change: &TreeChange) -> MemoryStore {
    let mut out = MemoryStore::new();
    for (cid, bytes) in &change.added {
        out.put(*cid, bytes.clone());
    }
    for cid in &change.proof {
        out.put(
            *cid,
            store
                .bytes(cid)
                .expect("proof node is in the store")
                .to_vec(),
        );
    }
    out
}

/// The official fixtures name the blocks a commit must carry so that a relay
/// can check it. Ours must carry the same ones: fewer and the relay refuses
/// the commit, more and we waste bytes on every write.
#[test]
fn commit_proof_fixtures() {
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
        let cid = |field: &str| Cid::parse(f[field].as_str().unwrap()).unwrap();

        // The fixture keys are not real repo paths, so build the starting
        // tree through the tree itself and the commit through the same code
        // path with the path check stepped around: see `raw_change` below.
        let mut store = MemoryStore::new();
        let mut tree = solarpds_mst::Tree::empty();
        for key in strings("keys") {
            tree.insert(&mut store, key.as_bytes(), value).unwrap();
        }
        let diff = tree.flush().unwrap();
        for (c, bytes) in diff.added {
            store.put(c, bytes);
        }
        assert_eq!(diff.root, cid("rootBeforeCommit"), "{name}");

        let change = raw_change(
            &mut store,
            &diff.root,
            &strings("adds"),
            &strings("dels"),
            value,
        );
        assert_eq!(change.root, cid("rootAfterCommit"), "{name}");

        let ours: BTreeSet<String> = change
            .added
            .iter()
            .map(|(c, _)| c.to_string())
            .chain(change.proof.iter().map(Cid::to_string))
            .collect();
        let theirs: BTreeSet<String> = strings("blocksInProof")
            .into_iter()
            .map(str::to_owned)
            .collect();
        let missing: Vec<_> = theirs.difference(&ours).collect();
        let extra: Vec<_> = ours.difference(&theirs).collect();
        assert!(
            missing.is_empty(),
            "{name}: blocks the fixture requires that we leave out: {missing:?}"
        );
        assert!(
            extra.is_empty(),
            "{name}: blocks we carry that the fixture does not: {extra:?}"
        );

        // And with only those blocks to hand, the check passes.
        let mut carried = event_blocks(&store, &change);
        invert(&mut carried, &change.root, &change.ops, &change.prev_root).unwrap();
    }
}

/// Like `apply_writes`, for keys that are not valid repo paths. It goes
/// through the same tree and the same reverse check.
fn raw_change(
    store: &mut MemoryStore,
    root: &Cid,
    adds: &[&str],
    dels: &[&str],
    value: Cid,
) -> TreeChange {
    let mut tree = solarpds_mst::Tree::open(*root);
    let mut ops = Vec::new();
    for key in adds {
        assert_eq!(tree.insert(store, key.as_bytes(), value).unwrap(), None);
        ops.push(RepoOp::Create {
            path: (*key).to_owned(),
            cid: value,
        });
    }
    for key in dels {
        assert_eq!(tree.remove(store, key.as_bytes()).unwrap(), Some(value));
        ops.push(RepoOp::Delete {
            path: (*key).to_owned(),
            prev: value,
        });
    }
    let diff = tree.flush().unwrap();
    let mut view = store.clone();
    for (c, bytes) in &diff.added {
        view.put(*c, bytes.clone());
    }
    let mut carried = Vec::new();
    for op in &ops {
        solarpds_mst::covering_proof(&mut view, &diff.root, op.path().as_bytes(), &mut carried)
            .unwrap();
    }
    // The reverse check must not need anything beyond what the rule names
    // and what is new.
    for cid in invert(&mut view, &diff.root, &ops, root).unwrap() {
        assert!(
            carried.contains(&cid) || diff.added.iter().any(|(a, _)| *a == cid),
            "reverse check read an unlisted node"
        );
    }
    let proof = carried
        .into_iter()
        .filter(|c| !diff.added.iter().any(|(a, _)| a == c))
        .collect();
    TreeChange {
        prev_root: *root,
        root: diff.root,
        ops,
        added: diff.added,
        removed: diff.removed,
        proof,
    }
}

fn path_on_layer(rng: &mut Rng, counter: &mut u64, tall: bool) -> String {
    const COLLECTIONS: &[&str] = &[
        "app.bsky.feed.post",
        "app.bsky.feed.like",
        "app.bsky.graph.follow",
        "com.example.thing",
    ];
    let collection = COLLECTIONS[rng.index(COLLECTIONS.len())];
    let want = if tall {
        Some(rng.below(5) as u32)
    } else {
        None
    };
    loop {
        *counter += 1;
        let path = format!("{collection}/{counter:013}");
        if want.is_none_or(|w| key_layer(path.as_bytes()) == w) {
            return path;
        }
    }
}

fn record(rng: &mut Rng) -> Cid {
    Cid::of_drisl(&rng.next_u64().to_be_bytes())
}

#[test]
fn random_commits_can_be_checked_from_their_own_blocks() {
    for seed in 1..=10u64 {
        let tall = seed % 2 == 0;
        let mut rng = Rng::new(seed);
        let mut counter = seed << 24;
        let mut model: BTreeMap<String, Cid> = BTreeMap::new();
        let mut store = MemoryStore::new();
        let mut root: Option<Cid> = None;

        for round in 0..150 {
            // Build a batch against the model.
            let mut scratch = model.clone();
            let mut owned: Vec<(u8, String, Cid)> = Vec::new();
            for _ in 0..1 + rng.index(8) {
                let free: Vec<&String> = scratch
                    .keys()
                    .filter(|k| !owned.iter().any(|o| &o.1 == *k))
                    .collect();
                let pick = (!free.is_empty()).then(|| free[rng.index(free.len())].clone());
                match (rng.below(10), pick) {
                    (0..=2, Some(path)) => {
                        scratch.remove(&path);
                        owned.push((2, path, record(&mut rng)));
                    }
                    (3..=4, Some(path)) => {
                        let cid = record(&mut rng);
                        scratch.insert(path.clone(), cid);
                        owned.push((1, path, cid));
                    }
                    _ => {
                        let (path, cid) = (
                            path_on_layer(&mut rng, &mut counter, tall),
                            record(&mut rng),
                        );
                        scratch.insert(path.clone(), cid);
                        owned.push((0, path, cid));
                    }
                }
            }
            let writes: Vec<Write<'_>> = owned
                .iter()
                .map(|(kind, path, cid)| match kind {
                    0 => Write::Create { path, cid: *cid },
                    1 => Write::Update { path, cid: *cid },
                    _ => Write::Delete { path },
                })
                .collect();

            let change = apply_writes(&mut store, root.as_ref(), &writes).unwrap();
            let what = format!("seed {seed} round {round}");
            assert_eq!(change.ops.len(), writes.len(), "{what}");
            // Each operation reports what was really there before.
            for op in &change.ops {
                match op {
                    RepoOp::Create { path, cid } => {
                        assert!(!model.contains_key(path), "{what}");
                        assert_eq!(scratch[path], *cid, "{what}");
                    }
                    RepoOp::Update { path, cid, prev } => {
                        assert_eq!(model[path], *prev, "{what}");
                        assert_eq!(scratch[path], *cid, "{what}");
                    }
                    RepoOp::Delete { path, prev } => assert_eq!(model[path], *prev, "{what}"),
                }
            }
            // No node is listed twice, none is both carried as new and as
            // unchanged context, and none of the context is something this
            // commit removed.
            let unique: BTreeSet<&Cid> = change.proof.iter().collect();
            assert_eq!(
                unique.len(),
                change.proof.len(),
                "{what}: a proof node listed twice"
            );
            for p in &change.proof {
                assert!(!change.added.iter().any(|(a, _)| a == p), "{what}");
                assert!(
                    store.contains(p),
                    "{what}: proof node is not an existing node"
                );
            }

            // A reader holding only the event's blocks can check the commit.
            let mut carried = event_blocks(&store, &change);
            let read = invert(&mut carried, &change.root, &change.ops, &change.prev_root)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            // The neighbour rule alone names everything our own reverse
            // check reads. If this ever fails, the rule and the tree code
            // have drifted apart.
            let mut by_rule = Vec::new();
            let mut after = store.clone();
            for (cid, bytes) in &change.added {
                after.put(*cid, bytes.clone());
            }
            for op in &change.ops {
                covering_proof(&mut after, &change.root, op.path().as_bytes(), &mut by_rule)
                    .unwrap();
            }
            for cid in &read {
                assert!(
                    by_rule.contains(cid),
                    "{what}: the reverse check read a node the rule does not name"
                );
            }
            // Every new node is named by the rule too, so a commit event
            // carries nothing but what the rule asks for.
            for (cid, _) in &change.added {
                assert!(
                    by_rule.contains(cid),
                    "{what}: a new node the rule does not name"
                );
            }
            // Take away any one node the check reads, and it fails cleanly.
            for cid in &read {
                let mut lacking = carried.clone();
                lacking.remove(cid);
                let err =
                    invert(&mut lacking, &change.root, &change.ops, &change.prev_root).unwrap_err();
                assert_eq!(
                    err,
                    WriteError::Tree(TreeError::MissingNode(*cid)),
                    "{what}"
                );
            }

            // A reader given a false account of the change must notice.
            if let Some(first) = change.ops.first() {
                let mut fewer = change.ops.clone();
                fewer.remove(0);
                assert!(
                    invert(
                        &mut carried.clone(),
                        &change.root,
                        &fewer,
                        &change.prev_root
                    )
                    .is_err(),
                    "{what}: op left out"
                );
                let mut wrong = change.ops.clone();
                wrong[0] = match first.clone() {
                    RepoOp::Create { path, .. } => RepoOp::Create {
                        path,
                        cid: record(&mut rng),
                    },
                    RepoOp::Update { path, cid, .. } => RepoOp::Update {
                        path,
                        cid,
                        prev: record(&mut rng),
                    },
                    RepoOp::Delete { path, .. } => RepoOp::Delete {
                        path,
                        prev: record(&mut rng),
                    },
                };
                assert!(
                    invert(
                        &mut carried.clone(),
                        &change.root,
                        &wrong,
                        &change.prev_root
                    )
                    .is_err(),
                    "{what}: op falsified"
                );
                let other_root = record(&mut rng);
                assert!(
                    invert(&mut carried.clone(), &change.root, &change.ops, &other_root).is_err(),
                    "{what}: wrong previous root"
                );
            }

            commit(&mut store, &change);
            root = Some(change.root);
            model = scratch;
        }
    }
}

#[test]
fn writes_that_must_be_refused() {
    let mut store = MemoryStore::new();
    let cid = Cid::of_drisl(b"r");
    let first = apply_writes(
        &mut store,
        None,
        &[Write::Create {
            path: "app.bsky.feed.post/3jzfcijpj2z2a",
            cid,
        }],
    )
    .unwrap();
    assert_eq!(first.prev_root, empty_tree().0);
    commit(&mut store, &first);
    let root = Some(first.root);
    let refuse = |store: &mut MemoryStore, writes: &[Write<'_>]| {
        apply_writes(store, root.as_ref(), writes).unwrap_err()
    };

    assert_eq!(
        refuse(
            &mut store,
            &[Write::Create {
                path: "app.bsky.feed.post/3jzfcijpj2z2a",
                cid
            }]
        ),
        WriteError::AlreadyExists(0)
    );
    assert_eq!(
        refuse(
            &mut store,
            &[Write::Update {
                path: "app.bsky.feed.post/missing",
                cid
            }]
        ),
        WriteError::NotFound(0)
    );
    assert_eq!(
        refuse(
            &mut store,
            &[Write::Delete {
                path: "app.bsky.feed.post/missing"
            }]
        ),
        WriteError::NotFound(0)
    );
    for bad in [
        "",
        "nopath",
        "/self",
        "app.bsky.feed.post/",
        "app.bsky.feed.post/a/b",
        "not-an-nsid/self",
        "app.bsky.feed.post/..",
    ] {
        assert_eq!(
            refuse(&mut store, &[Write::Delete { path: bad }]),
            WriteError::InvalidPath(0),
            "{bad:?}"
        );
    }
    // The same path twice in one commit, in any combination.
    assert_eq!(
        refuse(
            &mut store,
            &[
                Write::Create {
                    path: "a.b.c/x",
                    cid
                },
                Write::Delete { path: "a.b.c/y" },
                Write::Delete { path: "a.b.c/x" }
            ]
        ),
        WriteError::DuplicatePath(2)
    );
    // One past the limit, and exactly at it.
    let paths: Vec<String> = (0..=MAX_OPS).map(|i| format!("a.b.c/k{i}")).collect();
    let many: Vec<Write<'_>> = paths
        .iter()
        .map(|path| Write::Create { path, cid })
        .collect();
    assert_eq!(refuse(&mut store, &many), WriteError::TooManyOps);
    let change = apply_writes(&mut store, root.as_ref(), &many[..MAX_OPS]).unwrap();
    assert_eq!(change.ops.len(), MAX_OPS);

    // A refused batch changes nothing: the store still holds the first tree only.
    assert_eq!(store.len(), first.added.len());
    // An empty batch is a commit with no operations: same root, nothing to store.
    let nothing = apply_writes(&mut store, root.as_ref(), &[]).unwrap();
    assert_eq!(
        (
            nothing.root,
            nothing.added.len(),
            nothing.removed.len(),
            nothing.proof.len()
        ),
        (first.root, 0, 0, 0)
    );
}
