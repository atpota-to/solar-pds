//! Review probe: makes stores full of commit events of awkward kinds, for an
//! independent checker (indigo's VerifyCommitMessage) to read. Writes them
//! under $PROBE_OUT, one store per scenario, and prints each account's key.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::Repo;
use solarpds_drisl::Encoder;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{ImportOptions, RecordWrite, Store};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use std::collections::BTreeMap;
use std::path::PathBuf;

const DID: &str = "did:plc:pppppppppppppppppppppppp";
const START: u64 = 1_800_000_000_000_000;

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::K256, &[0x33; 32]).unwrap()
}

fn post(collection: &str, text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    Encoder::new(&mut out)
        .map(2)
        .text("text")
        .text(text)
        .text("$type")
        .text(collection);
    out
}

fn out_dir() -> Option<PathBuf> {
    std::env::var_os("PROBE_OUT").map(PathBuf::from)
}

fn fresh(name: &str) -> Option<Store> {
    let dir = out_dir()?;
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.db"));
    for suffix in ["", "-wal", "-shm"] {
        let mut p = path.clone().into_os_string();
        p.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(p));
    }
    Some(Store::open(&path).unwrap())
}

const COLLECTIONS: &[&str] = &[
    "app.bsky.feed.like",
    "app.bsky.feed.post",
    "app.bsky.graph.follow",
    "app.bsky.feed.repost",
];

/// Random batches of 1 to 200 mixed writes.
fn batches(store: &Store, seed: u64, rounds: usize, max_batch: u64) {
    let mut rng = Rng::new(seed);
    let mut have: BTreeMap<String, u64> = BTreeMap::new();
    let mut now = START;
    for round in 0..rounds {
        let n = 1 + rng.below(max_batch) as usize;
        let mut planned: Vec<(String, String, u8, Vec<u8>)> = Vec::new();
        let mut used = std::collections::BTreeSet::new();
        for i in 0..n {
            let roll = rng.below(100);
            let (collection, rkey, action) = if have.is_empty() || roll < 55 {
                let c = COLLECTIONS[rng.index(COLLECTIONS.len())];
                let rkey = if rng.chance(1, 2) {
                    Tid::from_parts(START + rng.below(1 << 40), 0)
                        .unwrap()
                        .to_string()
                } else {
                    format!("k{}", rng.below(1_000_000))
                };
                (c.to_string(), rkey, 0u8)
            } else {
                let idx = rng.index(have.len());
                let path = have.keys().nth(idx).unwrap().clone();
                let (c, r) = path.split_once('/').unwrap();
                (c.to_string(), r.to_string(), if roll < 80 { 1 } else { 2 })
            };
            let path = format!("{collection}/{rkey}");
            if !used.insert(path.clone()) || (action == 0 && have.contains_key(&path)) {
                continue;
            }
            let record = post(&collection, &format!("r{round}-{i}"));
            planned.push((collection, rkey, action, record));
        }
        let writes: Vec<RecordWrite<'_>> = planned
            .iter()
            .map(|(c, r, a, rec)| match a {
                0 => RecordWrite::Create {
                    collection: c,
                    rkey: r,
                    record: rec,
                },
                1 => RecordWrite::Update {
                    collection: c,
                    rkey: r,
                    record: rec,
                },
                _ => RecordWrite::Delete {
                    collection: c,
                    rkey: r,
                },
            })
            .collect();
        now += 1_000;
        match store.write(DID, &writes, now) {
            Ok(_) => {
                for (c, r, a, _) in &planned {
                    let path = format!("{c}/{r}");
                    if *a == 2 {
                        have.remove(&path);
                    } else {
                        have.insert(path, 0);
                    }
                }
            }
            Err(e) => panic!("round {round}: {e}"),
        }
    }
}

#[test]
fn make_batches() {
    let Some(store) = fresh("batches") else { return };
    std::fs::write(
        out_dir().unwrap().join("key.txt"),
        format!("did:key:{}", key().public().to_multikey()),
    )
    .unwrap();
    store.create_account(DID, &key(), START).unwrap();
    batches(&store, 42, 300, 200);
}

#[test]
fn make_singles_deep() {
    let Some(store) = fresh("singles") else { return };
    store.create_account(DID, &key(), START).unwrap();
    batches(&store, 7, 3000, 1);
}

/// Everything deleted again, one at a time and then in one batch, so the
/// tree goes back to empty; then a record again; then an update to the
/// same bytes.
#[test]
fn make_emptying() {
    let Some(store) = fresh("emptying") else { return };
    store.create_account(DID, &key(), START).unwrap();
    let mut now = START;
    let records: Vec<(String, Vec<u8>)> = (0..300)
        .map(|n| {
            (
                Tid::from_parts(START + n * 7919, 0).unwrap().to_string(),
                post("app.bsky.feed.post", &format!("{n}")),
            )
        })
        .collect();
    let creates: Vec<RecordWrite<'_>> = records
        .iter()
        .take(200)
        .map(|(r, rec)| RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: r,
            record: rec,
        })
        .collect();
    now += 1000;
    store.write(DID, &creates, now).unwrap();
    // One at a time down to nothing.
    for (r, _) in records.iter().take(200) {
        now += 1000;
        store
            .write(
                DID,
                &[RecordWrite::Delete {
                    collection: "app.bsky.feed.post",
                    rkey: r,
                }],
                now,
            )
            .unwrap();
    }
    // Up again and down in one batch.
    now += 1000;
    store.write(DID, &creates, now).unwrap();
    let deletes: Vec<RecordWrite<'_>> = records
        .iter()
        .take(200)
        .map(|(r, _)| RecordWrite::Delete {
            collection: "app.bsky.feed.post",
            rkey: r,
        })
        .collect();
    now += 1000;
    store.write(DID, &deletes, now).unwrap();
    // One record, updated to the same bytes, twice.
    let (r, rec) = &records[250];
    for w in [
        RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: r,
            record: rec,
        },
        RecordWrite::Update {
            collection: "app.bsky.feed.post",
            rkey: r,
            record: rec,
        },
        RecordWrite::Update {
            collection: "app.bsky.feed.post",
            rkey: r,
            record: rec,
        },
        RecordWrite::Delete {
            collection: "app.bsky.feed.post",
            rkey: r,
        },
    ] {
        now += 1000;
        store.write(DID, &[w], now).unwrap();
    }
}

/// An imported repo, given its key, then written to.
#[test]
fn make_imported() {
    let Some(mut store) = fresh("imported") else { return };
    let repo = Repo::build(DID, 2000, 9);
    let car = repo.car();
    store
        .import_repo(&mut car.as_slice(), &ImportOptions::default())
        .unwrap();
    store.set_signing_key(DID, &key()).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    let _ = account;
    let paths: Vec<String> = repo.records.keys().cloned().collect();
    let mut rng = Rng::new(5);
    let mut now = START;
    for i in 0..200 {
        let path = &paths[rng.index(paths.len())];
        let (c, r) = path.split_once('/').unwrap();
        let rec = post(c, &format!("updated {i}"));
        now += 1000;
        // Update or delete whatever is there; ignore NotFound for paths
        // already deleted.
        let w = if i % 3 == 0 {
            RecordWrite::Delete {
                collection: c,
                rkey: r,
            }
        } else {
            RecordWrite::Update {
                collection: c,
                rkey: r,
                record: &rec,
            }
        };
        let _ = store.write(DID, &[w], now);
    }
}

fn height(key: &str) -> u32 {
    let digest = solarpds_drisl::sha256(key.as_bytes());
    let mut zeros = 0;
    for b in digest {
        if b == 0 {
            zeros += 8;
            continue;
        }
        zeros += b.leading_zeros();
        break;
    }
    zeros / 2
}

/// Batches of creates, updates and deletes over keys high in the tree.
#[test]
fn make_tall_batches() {
    let Some(store) = fresh("tall_batches") else { return };
    store.create_account(DID, &key(), START).unwrap();
    let mut pool: Vec<String> = Vec::new();
    let mut counts = [0usize; 7];
    let mut n = 0u64;
    while counts.iter().take(6).any(|&c| c < 25) || counts[6] < 3 {
        let rkey = format!("t{n:09}");
        let h = height(&format!("app.bsky.feed.post/{rkey}")) as usize;
        if h < 7 && counts[h] < if h < 6 { 25 } else { 3 } {
            counts[h] += 1;
            pool.push(rkey);
        }
        n += 1;
    }
    let mut rng = Rng::new(77);
    let mut have = std::collections::BTreeSet::new();
    let mut now = START;
    for round in 0..600 {
        let size = 1 + rng.below(30) as usize;
        let mut chosen = std::collections::BTreeSet::new();
        while chosen.len() < size {
            chosen.insert(pool[rng.index(pool.len())].clone());
        }
        let recs: Vec<(String, Vec<u8>)> = chosen
            .iter()
            .map(|r| (r.clone(), post("app.bsky.feed.post", &format!("{round} {r}"))))
            .collect();
        let writes: Vec<RecordWrite<'_>> = recs
            .iter()
            .map(|(r, rec)| {
                if have.contains(r) {
                    if rng.chance(1, 3) {
                        RecordWrite::Update {
                            collection: "app.bsky.feed.post",
                            rkey: r,
                            record: rec,
                        }
                    } else {
                        RecordWrite::Delete {
                            collection: "app.bsky.feed.post",
                            rkey: r,
                        }
                    }
                } else {
                    RecordWrite::Create {
                        collection: "app.bsky.feed.post",
                        rkey: r,
                        record: rec,
                    }
                }
            })
            .collect();
        now += 1000;
        store.write(DID, &writes, now).unwrap();
        for w in &writes {
            match w {
                RecordWrite::Create { rkey, .. } => {
                    have.insert(rkey.to_string());
                }
                RecordWrite::Delete { rkey, .. } => {
                    have.remove(*rkey);
                }
                RecordWrite::Update { .. } => {}
            }
        }
    }
}
