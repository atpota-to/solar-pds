//! Writes: commits made by the store, and the events that announce them,
//! checked the way a relay checks them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir};
use solarpds_drisl::{Cid, Encoder, Value};
use solarpds_mst::{MemoryStore, Visit, WalkOptions, walk};
use solarpds_repo::{CarReader, Commit, Curve, RepoOp, SigningKey, invert};
use solarpds_store::{Expect, ImportOptions, RecordWrite, Store, WriteError};
use solarpds_syntax::Tid;
use solarpds_testkit::Rng;
use std::collections::BTreeMap;

const DID: &str = "did:plc:wwwwwwwwwwwwwwwwwwwwwwww";
const START: u64 = 1_800_000_000_000_000;

fn key() -> SigningKey {
    SigningKey::from_bytes(Curve::P256, &[0x21; 32]).unwrap()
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

/// A frame split into its header and body. The strict decoder reads one
/// object and nothing after it, so the header's end is found by trying: it
/// is a few bytes long.
fn frame(bytes: &[u8]) -> (Value, Value) {
    let split = (1..bytes.len().min(64))
        .find(|&n| Value::decode(&bytes[..n]).is_ok())
        .expect("no header");
    (
        Value::decode(&bytes[..split]).unwrap(),
        Value::decode(&bytes[split..]).unwrap(),
    )
}

fn text(v: &Value) -> &str {
    match v {
        Value::Text(t) => t,
        other => panic!("not text: {other:?}"),
    }
}

fn int(v: &Value) -> i64 {
    match v {
        Value::Int(i) => *i,
        other => panic!("not an integer: {other:?}"),
    }
}

fn cid(v: &Value) -> Cid {
    match v {
        Value::Link(bytes) => Cid::from_bytes(bytes).unwrap(),
        other => panic!("not a link: {other:?}"),
    }
}

/// Checks a commit event as a relay would, with only the blocks it carries:
/// the commit is signed by `key`, it follows `prev`, and running the
/// operations backwards from its tree arrives at the tree before.
/// Returns the commit and the operations.
fn check_commit_event(
    frame_bytes: &[u8],
    seq: i64,
    key: &SigningKey,
    prev: Option<(Tid, Cid)>,
) -> (Commit, Vec<RepoOp>) {
    let (header, body) = frame(frame_bytes);
    assert_eq!(header.get("t"), Some(&Value::Text("#commit".into())));
    assert_eq!(header.get("op"), Some(&Value::Int(1)));
    assert_eq!(int(body.get("seq").unwrap()), seq);
    for (field, want) in [("rebase", false), ("tooBig", false)] {
        assert_eq!(body.get(field), Some(&Value::Bool(want)));
    }
    assert_eq!(body.get("blobs"), Some(&Value::Array(vec![])));
    assert!(text(body.get("time").unwrap()).ends_with('Z'));
    let Some(Value::Bytes(car)) = body.get("blocks") else {
        panic!("no blocks");
    };
    let reader = CarReader::new(car).unwrap();
    let root = reader.roots()[0];
    assert_eq!(root, cid(body.get("commit").unwrap()));
    let mut held = MemoryStore::new();
    for block in reader {
        let (cid, data) = block.unwrap();
        assert!(cid.matches(data));
        held.put(cid, data.to_vec());
    }
    let commit = Commit::decode(held.bytes(&root).unwrap()).unwrap();
    commit.verify(&key.public()).unwrap();
    assert_eq!(text(body.get("repo").unwrap()), commit.did);
    assert_eq!(text(body.get("rev").unwrap()), commit.rev.to_string());
    let Some(Value::Array(ops)) = body.get("ops") else {
        panic!("no ops");
    };
    let ops: Vec<RepoOp> = ops
        .iter()
        .map(|op| {
            let path = text(op.get("path").unwrap()).to_owned();
            match text(op.get("action").unwrap()) {
                "create" => {
                    assert!(op.get("prev").is_none());
                    RepoOp::Create {
                        path,
                        cid: cid(op.get("cid").unwrap()),
                    }
                }
                "update" => RepoOp::Update {
                    path,
                    cid: cid(op.get("cid").unwrap()),
                    prev: cid(op.get("prev").unwrap()),
                },
                "delete" => {
                    assert_eq!(op.get("cid"), Some(&Value::Null));
                    RepoOp::Delete {
                        path,
                        prev: cid(op.get("prev").unwrap()),
                    }
                }
                other => panic!("{other}"),
            }
        })
        .collect();
    // New and changed records come with the event.
    for op in &ops {
        if let RepoOp::Create { cid, .. } | RepoOp::Update { cid, .. } = op {
            assert!(
                held.bytes(cid).is_some(),
                "{} came without its record",
                op.path()
            );
        }
    }
    match prev {
        Some((rev, data)) => {
            assert_eq!(text(body.get("since").unwrap()), rev.to_string());
            assert_eq!(cid(body.get("prevData").unwrap()), data);
            assert!(commit.rev > rev);
            invert(&mut held, &commit.data, &ops, &data)
                .unwrap_or_else(|e| panic!("seq {seq}: a relay would refuse this: {e}"));
        }
        None => {
            assert_eq!(body.get("since"), Some(&Value::Null));
            assert!(body.get("prevData").is_none());
        }
    }
    (commit, ops)
}

/// Every record in the store's export of the account, by path.
fn exported(store: &Store) -> BTreeMap<String, Cid> {
    let mut car = Vec::new();
    store.export_repo(DID, &mut car).unwrap();
    let reader = CarReader::new(&car).unwrap();
    let root = reader.roots()[0];
    let mut held = MemoryStore::new();
    for block in reader {
        let (cid, data) = block.unwrap();
        held.put(cid, data.to_vec());
    }
    let commit = Commit::decode(held.bytes(&root).unwrap()).unwrap();
    commit.verify(&key().public()).unwrap();
    let mut out = BTreeMap::new();
    walk(&mut held, &commit.data, WalkOptions::default(), |visit| {
        if let Visit::Leaf { key, value } = visit {
            out.insert(String::from_utf8(key.to_vec()).unwrap(), *value);
        }
        true
    })
    .unwrap();
    // Every record the tree names is in the export.
    for cid in out.values() {
        assert!(held.bytes(cid).is_some());
    }
    out
}

#[test]
fn a_new_account_announces_itself() {
    let dir = TempDir::new("new-account");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let made = store.create_account(DID, &key(), START).unwrap();
    assert!(matches!(
        store.create_account(DID, &key(), START),
        Err(WriteError::AccountExists)
    ));
    let events = store.events_after(0, 100).unwrap();
    let kinds: Vec<String> = events
        .iter()
        .map(|(_, f)| text(frame(f).0.get("t").unwrap()).to_owned())
        .collect();
    assert_eq!(kinds, ["#identity", "#account", "#commit"]);
    assert_eq!(events[2].0, made.seq.unwrap());
    let (_, account) = frame(&events[1].1);
    assert_eq!(account.get("active"), Some(&Value::Bool(true)));
    let (commit, ops) = check_commit_event(&events[2].1, made.seq.unwrap(), &key(), None);
    assert!(ops.is_empty());
    assert_eq!(commit.rev, made.rev);
    assert_eq!(exported(&store), BTreeMap::new());
    assert_eq!(
        store.event_range().unwrap(),
        Some((events[0].0, made.seq.unwrap()))
    );
}

/// Hundreds of batches of random writes, each checked against a plain map:
/// the repo the store exports, and the event, as a relay checks it.
#[test]
fn random_writes_agree_with_a_model() {
    let dir = TempDir::new("random-writes");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let mut rng = Rng::new(0x7772_6974);
    let mut model: BTreeMap<String, Cid> = BTreeMap::new();
    let mut now = START;
    let mut prev = {
        let account = store.account(DID).unwrap().unwrap();
        (account.rev, account.data)
    };
    let collections = [
        "app.bsky.feed.post",
        "app.bsky.feed.like",
        "app.bsky.graph.follow",
    ];
    let mut last_seq = store.event_range().unwrap().unwrap().1;
    for round in 0..300 {
        // Sometimes the clock stands still or goes back: revisions must
        // still rise.
        now = match rng.below(10) {
            0 => now,
            1 => now - 5_000_000,
            _ => now + 1 + rng.below(3_000_000),
        };
        let mut owned: Vec<(String, String, Option<Vec<u8>>, u8)> = Vec::new();
        let mut used = std::collections::BTreeSet::new();
        for _ in 0..1 + rng.below(8) {
            let existing: Vec<&String> = model.keys().collect();
            // Creates half the time, so the repo grows as it is changed.
            // Now and then an update to the record already there, which
            // changes nothing and is left out of the commit.
            let kind = if existing.is_empty() || rng.chance(1, 2) {
                0
            } else if rng.chance(1, 10) {
                3
            } else {
                1 + rng.below(2) as u8
            };
            let path = if kind == 0 {
                let collection = collections[rng.index(collections.len())];
                let rkey = Tid::from_parts(START + rng.below(1 << 40), 0).unwrap();
                format!("{collection}/{rkey}")
            } else {
                existing[rng.index(existing.len())].clone()
            };
            if !used.insert(path.clone()) || (kind == 0 && model.contains_key(&path)) {
                continue;
            }
            let (collection, rkey) = path.split_once('/').unwrap();
            let record = match kind {
                2 => None,
                3 => {
                    let account = store.account(DID).unwrap().unwrap();
                    Some(
                        store
                            .record(&account, collection, rkey)
                            .unwrap()
                            .unwrap()
                            .bytes,
                    )
                }
                _ => Some(post(collection, &format!("round {round} {path}"))),
            };
            owned.push((collection.into(), rkey.into(), record, kind));
        }
        let writes: Vec<RecordWrite<'_>> = owned
            .iter()
            .map(|(collection, rkey, record, kind)| match kind {
                0 => RecordWrite::Create {
                    collection,
                    rkey,
                    record: record.as_deref().unwrap(),
                },
                1 | 3 => RecordWrite::Update {
                    collection,
                    rkey,
                    record: record.as_deref().unwrap(),
                },
                _ => RecordWrite::Delete { collection, rkey },
            })
            .collect();
        let done = store.write(DID, &writes, now).unwrap();
        let unchanged = owned.iter().filter(|w| w.3 == 3).count();
        if unchanged == owned.len() {
            assert_eq!(done.seq, None, "round {round}");
            assert_eq!(store.event_range().unwrap().unwrap().1, last_seq);
            continue;
        }
        for ((collection, rkey, record, _), cid) in owned.iter().zip(&done.records) {
            let path = format!("{collection}/{rkey}");
            match record {
                Some(bytes) => {
                    assert_eq!(*cid, Some(Cid::of_drisl(bytes)));
                    model.insert(path, Cid::of_drisl(bytes));
                }
                None => {
                    model.remove(&path);
                }
            }
        }
        assert!(done.seq.unwrap() > last_seq);
        last_seq = done.seq.unwrap();
        let events = store.events_after(done.seq.unwrap() - 1, 10).unwrap();
        assert_eq!(events.len(), 1);
        let (commit, ops) = check_commit_event(&events[0].1, done.seq.unwrap(), &key(), Some(prev));
        assert_eq!(ops, done.ops);
        assert_eq!(ops.len(), owned.len() - unchanged, "round {round}");
        assert_eq!(commit.rev, done.rev);
        prev = (commit.rev, commit.data);
        if round % 25 == 0 || round == 299 {
            assert_eq!(exported(&store), model, "round {round}");
        }
    }
    assert!(model.len() > 200, "{}", model.len());
    // The record table agrees with the tree, record by record.
    let account = store.account(DID).unwrap().unwrap();
    for (path, cid) in &model {
        let (collection, rkey) = path.split_once('/').unwrap();
        assert_eq!(
            store
                .record(&account, collection, rkey)
                .unwrap()
                .unwrap()
                .cid,
            *cid
        );
    }
    // Everything deleted, 200 at a time, down to the empty tree.
    let paths: Vec<String> = model.keys().cloned().collect();
    for batch in paths.chunks(200) {
        let writes: Vec<RecordWrite<'_>> = batch
            .iter()
            .map(|path| {
                let (collection, rkey) = path.split_once('/').unwrap();
                RecordWrite::Delete { collection, rkey }
            })
            .collect();
        now += 1_000;
        let done = store.write(DID, &writes, now).unwrap();
        let events = store.events_after(done.seq.unwrap() - 1, 10).unwrap();
        let (commit, ops) = check_commit_event(&events[0].1, done.seq.unwrap(), &key(), Some(prev));
        assert_eq!(ops.len(), batch.len());
        prev = (commit.rev, commit.data);
    }
    assert_eq!(exported(&store), BTreeMap::new());
    assert_eq!(prev.1, solarpds_repo::empty_tree().0);
}

/// After real writes, blocks carry different revisions, and an export since
/// one of them holds what the later commits wrote.
#[test]
fn a_diff_after_writes_holds_what_they_wrote() {
    let dir = TempDir::new("diff-after-writes");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let mut written = Vec::new();
    for n in 0..40u64 {
        let rkey = Tid::from_parts(START + n, 0).unwrap().to_string();
        let record = post("app.bsky.feed.post", &format!("{n}"));
        let done = store
            .write(
                DID,
                &[RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: &rkey,
                    record: &record,
                }],
                START + 1_000_000 * (n + 1),
            )
            .unwrap();
        written.push((done.rev, Cid::of_drisl(&record)));
    }
    let account = store.account(DID).unwrap().unwrap();
    let (since, _) = written[29];
    let mut export = store.export_start(&account, Some(since));
    let mut car = Vec::new();
    while store.export_next(&mut export, &mut car, 4096).unwrap() {}
    let got: Vec<Cid> = CarReader::new(&car)
        .unwrap()
        .map(|b| b.unwrap().0)
        .collect();
    for (_, cid) in &written[30..] {
        assert!(got.contains(cid));
    }
    for (_, cid) in &written[..30] {
        assert!(!got.contains(cid));
    }
}

#[test]
fn writes_that_are_refused_change_nothing() {
    let dir = TempDir::new("refused-writes");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let record = post("app.bsky.feed.post", "first");
    let create = |rkey: &'static str, record: &'static [u8]| RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey,
        record,
    };
    let record: &'static [u8] = Box::leak(record.into_boxed_slice());
    store.write(DID, &[create("a", record)], START + 1).unwrap();
    let before = (store.account(DID).unwrap(), store.event_range().unwrap());

    let wrong_type: &'static [u8] = Box::leak(post("app.bsky.feed.like", "x").into_boxed_slice());
    let blob = Cid::of_raw(b"never uploaded");
    let with_blob: &'static [u8] =
        Box::leak(common::post_with_image("x", &blob, "image/png", 14).into_boxed_slice());
    let mut untyped = Vec::new();
    Encoder::new(&mut untyped).map(1).text("text").text("x");
    let untyped: &'static [u8] = Box::leak(untyped.into_boxed_slice());
    let cases: Vec<(Vec<RecordWrite<'static>>, &str)> = vec![
        (vec![create("a", record)], "AlreadyExists"),
        (
            vec![RecordWrite::Update {
                collection: "app.bsky.feed.post",
                rkey: "missing",
                record,
            }],
            "NotFound",
        ),
        (
            vec![RecordWrite::Delete {
                collection: "app.bsky.feed.post",
                rkey: "missing",
            }],
            "NotFound",
        ),
        (vec![create("b", wrong_type)], "not its collection"),
        (vec![create("f", untyped)], "it has no $type"),
        (vec![create("c", b"\xff")], "InvalidRecord"),
        (vec![create("d", with_blob)], "BlobNotFound"),
        (
            vec![create("e", record), create("e", record)],
            "DuplicatePath",
        ),
        (vec![create("bad key!", record)], "InvalidPath"),
    ];
    for (writes, want) in cases {
        let refused = store.write(DID, &writes, START + 2).unwrap_err();
        assert!(format!("{refused:?}").contains(want), "{want}: {refused:?}");
        assert_eq!(
            (store.account(DID).unwrap(), store.event_range().unwrap()),
            before,
            "{want}"
        );
    }
    assert!(matches!(
        store.write("did:plc:nobody2222222222222222", &[], START),
        Err(WriteError::NoSuchAccount)
    ));
}

/// An imported repo can be written to once the store holds a key for it,
/// and the first commit follows on from the imported one.
#[test]
fn an_imported_repo_is_written_to_with_its_key() {
    let dir = TempDir::new("imported-writes");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let repo = Repo::build("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", 50, 9);
    store
        .import_repo(&mut &repo.car()[..], &ImportOptions::default())
        .unwrap();
    let record = post("app.bsky.feed.post", "after the move");
    let write = [RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "3moved2222222",
        record: &record,
    }];
    assert!(matches!(
        store.write(&repo.did, &write, START),
        Err(WriteError::NoSigningKey)
    ));
    let new_key = key();
    store.set_signing_key(&repo.did, &new_key).unwrap();
    let done = store.write(&repo.did, &write, START).unwrap();
    let events = store.events_after(0, 10).unwrap();
    assert_eq!(events.len(), 1);
    check_commit_event(
        &events[0].1,
        done.seq.unwrap(),
        &new_key,
        Some((repo.commit.rev, repo.commit.data)),
    );
}

/// Somebody who comes here has a commit that the server they left has signed.
/// Once they are active here it is this store's, at the same tree, and whoever
/// hears of it can check it. That is done once, and never without the key, or for
/// a document that names another.
#[test]
fn a_commit_that_another_server_signed_is_signed_anew_when_the_account_is_activated() {
    let key_here = key();
    let other = SigningKey::from_bytes(Curve::K256, &[0x22; 32]).unwrap();
    // By which key the document names; none if it is not kept.
    for (name, names, anew) in [
        ("named", Some(&key_here), true),
        ("none", None, true),
        ("other", Some(&other), false),
        ("no-key", Some(&key_here), false),
    ] {
        let dir = TempDir::new(&format!("signed-anew-{name}"));
        let mut store = Store::open(&dir.file("s.db")).unwrap();
        let repo = Repo::build(DID, 50, 9);
        let options = ImportOptions {
            deactivated: true,
            ..ImportOptions::default()
        };
        store.import_repo(&mut &repo.car()[..], &options).unwrap();
        if name != "no-key" {
            store.set_signing_key(DID, &key_here).unwrap();
        }
        if let Some(names) = names {
            store
                .set_identity(DID, Some("w.test"), &doc_naming(names), START)
                .unwrap();
        }
        let was = store.account(DID).unwrap().unwrap();
        let last = store.event_range().unwrap().map_or(0, |(_, last)| last);
        store.activate(DID, START + 1).unwrap();
        let is = store.account(DID).unwrap().unwrap();
        assert_eq!(is.data, was.data);
        assert_eq!(is.rev > was.rev, anew, "{name}");
        assert_eq!(is.commit != was.commit, anew, "{name}");

        let events = store.events_after(last, 10).unwrap();
        let (_, sync) = frame(&events.last().unwrap().1);
        assert_eq!(text(sync.get("rev").unwrap()), is.rev.to_string());
        let Some(Value::Bytes(car)) = sync.get("blocks") else {
            panic!("no blocks")
        };
        let (cid, bytes) = CarReader::new(car.as_slice())
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(cid, is.commit);
        let commit = Commit::decode(bytes).unwrap();
        assert_eq!(commit.verify(&key_here.public()).is_ok(), anew, "{name}");

        // Once is enough.
        store.deactivate(DID, START + 2).unwrap();
        store.activate(DID, START + 3).unwrap();
        assert_eq!(store.account(DID).unwrap().unwrap(), is, "{name}");
    }
}

/// The numbers of all events that are kept, oldest first.
fn numbers(store: &Store) -> Vec<i64> {
    let events = store.events_after(0, 100_000).unwrap();
    events.into_iter().map(|(seq, _)| seq).collect()
}

/// Old events are trimmed a few at a time, and a number is never used
/// twice.
#[test]
fn old_events_are_trimmed_and_numbers_never_reused() {
    let dir = TempDir::new("trim");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let record = post("app.bsky.feed.post", "x");
    let mut seqs = Vec::new();
    for n in 0..200u64 {
        let rkey = format!("k{n}");
        let done = store
            .write(
                DID,
                &[RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: &rkey,
                    record: &record,
                }],
                START + n,
            )
            .unwrap();
        seqs.push(done.seq.unwrap());
    }
    // Three for the account and one for each write.
    let first = store.events_after(0, 1).unwrap()[0].0;
    let (low, high) = store.event_range().unwrap().unwrap();
    assert_eq!((low, high), (first, *seqs.last().unwrap()));
    assert_eq!(numbers(&store).len(), 203);
    // Four days later, each commit clears out a few of the old ones.
    let later = START + 4 * 24 * 3600 * 1_000_000;
    for n in 0..3u64 {
        let rkey = format!("later{n}");
        store
            .write(
                DID,
                &[RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: &rkey,
                    record: &record,
                }],
                later + n,
            )
            .unwrap();
    }
    let kept = numbers(&store);
    assert_eq!(kept.len(), 203 + 3 - 3 * 64);
    // The front is where they go from.
    assert_eq!(kept[0], seqs[3 * 64 - 3]);
    let later_number = i64::try_from(later).unwrap();
    assert_eq!(kept[11..], [0, 1, 2].map(|n| later_number + n));
    // Every old one gone, and the numbers carry on from where they were.
    for n in 0..3u64 {
        let rkey = format!("more{n}");
        store
            .write(
                DID,
                &[RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: &rkey,
                    record: &record,
                }],
                later + 10 + n,
            )
            .unwrap();
    }
    let kept = numbers(&store);
    assert_eq!(kept, [0, 1, 2, 10, 11, 12].map(|n| later_number + n));
    let high = kept[5];
    // A number is not used again even when the newest event is gone, which
    // trimming never does, but nothing else should depend on: SQLite gives a
    // plain table's next row the largest number there plus one.
    rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .execute("DELETE FROM event", [])
        .unwrap();
    let done = store
        .write(
            DID,
            &[RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey: "after-emptying",
                record: &record,
            }],
            later,
        )
        .unwrap();
    assert_eq!(done.seq, Some(high + 1));
}

/// An update to the record already there changes nothing: alone it makes no
/// commit, and in a batch it is left out of the commit. A relay refuses an
/// update op whose record is the one it replaces.
#[test]
fn an_update_to_the_same_record_is_left_out() {
    let dir = TempDir::new("same-record");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let record = post("app.bsky.feed.post", "unchanged");
    let update = RecordWrite::Update {
        collection: "app.bsky.feed.post",
        rkey: "a",
        record: &record,
    };
    store
        .write(
            DID,
            &[RecordWrite::Create {
                collection: "app.bsky.feed.post",
                rkey: "a",
                record: &record,
            }],
            START + 1,
        )
        .unwrap();
    let before = (store.account(DID).unwrap(), store.event_range().unwrap());
    let done = store.write(DID, &[update], START + 2).unwrap();
    assert_eq!(done.seq, None);
    assert!(done.ops.is_empty());
    assert_eq!(done.records, vec![Some(Cid::of_drisl(&record))]);
    assert_eq!(
        (store.account(DID).unwrap(), store.event_range().unwrap()),
        before
    );
    // With a real change beside it, the commit holds only the change.
    let other = post("app.bsky.feed.post", "new");
    let done = store
        .write(
            DID,
            &[
                update,
                RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: "b",
                    record: &other,
                },
            ],
            START + 3,
        )
        .unwrap();
    let events = store.events_after(done.seq.unwrap() - 1, 10).unwrap();
    let (_, ops) = check_commit_event(
        &events[0].1,
        done.seq.unwrap(),
        &key(),
        Some((
            before.0.as_ref().unwrap().rev,
            before.0.as_ref().unwrap().data,
        )),
    );
    assert_eq!(ops.len(), 1);
    assert_eq!(ops, done.ops);
}

/// A DID document as the store keeps it, naming `key` as the account's.
fn doc_naming(key: &SigningKey) -> Vec<u8> {
    let json = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://w.test"],"verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{}"}}]}}"##,
        key.public().to_multikey()
    );
    let mut out = Vec::new();
    assert!(
        solarpds_drisl::from_json(json.as_bytes())
            .unwrap()
            .encode(&mut out)
    );
    out
}

/// The store signs only with the key the account's DID document names,
/// when it has the document: anything else every relay would refuse.
#[test]
fn a_key_the_document_does_not_name_signs_nothing() {
    let dir = TempDir::new("key-not-named");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let record = post("app.bsky.feed.post", "x");
    let write = [RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "a",
        record: &record,
    }];
    let other = SigningKey::from_bytes(Curve::K256, &[0x22; 32]).unwrap();
    store
        .set_identity(DID, Some("w.test"), &doc_naming(&other), START + 1)
        .unwrap();
    let before = store.event_range().unwrap();
    assert!(matches!(
        store.write(DID, &write, START + 2),
        Err(WriteError::KeyNotInDocument)
    ));
    assert_eq!(store.event_range().unwrap(), before);
    store
        .set_identity(DID, Some("w.test"), &doc_naming(&key()), START + 3)
        .unwrap();
    store.write(DID, &write, START + 4).unwrap();
}

/// A new handle or document is announced, so that relays and app views
/// look the account up again.
#[test]
fn a_new_identity_is_announced() {
    let dir = TempDir::new("identity-event");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let (_, before) = store.event_range().unwrap().unwrap();
    store
        .set_identity(DID, Some("W.Test"), &doc_naming(&key()), START + 1)
        .unwrap();
    let events = store.events_after(before, 10).unwrap();
    assert_eq!(events.len(), 1);
    let (header, body) = frame(&events[0].1);
    assert_eq!(text(header.get("t").unwrap()), "#identity");
    assert_eq!(text(body.get("did").unwrap()), DID);
    assert_eq!(text(body.get("handle").unwrap()), "w.test");
    assert_eq!(int(body.get("seq").unwrap()), before + 1);
}

/// A store is made its owner's alone, and a key is not put in one that
/// others can read.
#[cfg(unix)]
#[test]
fn a_key_goes_only_into_a_private_store() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("private-store");
    let made = Store::open(&dir.file("new.db")).unwrap();
    let mode = std::fs::metadata(dir.file("new.db"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    drop(made);
    // A store whose file others can read, as one made before this was so.
    std::fs::write(dir.file("open.db"), b"").unwrap();
    std::fs::set_permissions(dir.file("open.db"), std::fs::Permissions::from_mode(0o644)).unwrap();
    let store = Store::open(&dir.file("open.db")).unwrap();
    assert!(matches!(
        store.create_account(DID, &key(), START),
        Err(WriteError::Store(solarpds_store::Error::NotPrivate(_)))
    ));
    assert_eq!(store.account(DID).unwrap(), None);
    // The database file alone put right is not enough: SQLite made the log
    // files with its old mode.
    std::fs::set_permissions(dir.file("open.db"), std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(dir.file("open.db-wal").exists());
    assert!(matches!(
        store.create_account(DID, &key(), START),
        Err(WriteError::Store(solarpds_store::Error::NotPrivate(path))) if path.ends_with("open.db-wal")
    ));
    for name in ["open.db-wal", "open.db-shm"] {
        std::fs::set_permissions(dir.file(name), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    store.create_account(DID, &key(), START).unwrap();
    std::fs::set_permissions(dir.file("open.db"), std::fs::Permissions::from_mode(0o640)).unwrap();
    assert!(matches!(
        store.set_signing_key(DID, &key()),
        Err(solarpds_store::Error::NotPrivate(_))
    ));
}

/// Events are in order of time as well as of number: one written while
/// the clock is behind takes the newest time already seen.
#[test]
fn events_never_go_back_in_time() {
    let dir = TempDir::new("event-times");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let record = post("app.bsky.feed.post", "x");
    for (n, now) in [START + 10, START - 1_000_000, START + 20]
        .into_iter()
        .enumerate()
    {
        let rkey = format!("k{n}");
        store
            .write(
                DID,
                &[RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: &rkey,
                    record: &record,
                }],
                now,
            )
            .unwrap();
    }
    let times: Vec<i64> = rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .prepare("SELECT time FROM event ORDER BY seq")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let start = START as i64;
    assert_eq!(
        times,
        [start, start, start, start + 10, start + 10, start + 20]
    );
}

/// Whatever the events' times say, the log keeps at most a set number: here
/// twenty thousand young ones and a hundred more, and each commit trims 64
/// from the front. Their numbers have gaps, and it goes by how many there are.
#[test]
fn the_log_has_a_ceiling() {
    use solarpds_store::MAX_EVENTS_KEPT;
    let dir = TempDir::new("event-ceiling");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    {
        let mut conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
        let tx = conn.transaction().unwrap();
        let mut insert = tx
            .prepare("INSERT INTO event (seq, account, time, frame) VALUES (?1, 1, ?2, x'')")
            .unwrap();
        for n in 1..=MAX_EVENTS_KEPT + 100 {
            let start = START as i64;
            insert.execute([start + 1_000 * n, start]).unwrap();
        }
        drop(insert);
        tx.commit().unwrap();
    }
    let most = usize::try_from(MAX_EVENTS_KEPT).unwrap();
    let before = numbers(&store);
    assert_eq!(before.len(), most + 103);
    let record = post("app.bsky.feed.post", "x");
    for n in 0..3u64 {
        let rkey = format!("k{n}");
        store
            .write(
                DID,
                &[RecordWrite::Create {
                    collection: "app.bsky.feed.post",
                    rkey: &rkey,
                    record: &record,
                }],
                START + 1 + n,
            )
            .unwrap();
    }
    // Each commit adds its own event first: 104 over, then 41, then 1.
    let after = numbers(&store);
    assert_eq!(after.len(), most);
    assert_eq!(after[0], before[64 + 41 + 1]);
}

/// An account deactivated, as one moved away is, takes no writes, and
/// relays are told; activated, as one moved in is, relays are told it is
/// active, who it is and where its repo stands, in the reference's order.
#[test]
fn deactivated_and_activated() {
    let dir = TempDir::new("status");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    store
        .set_identity(DID, Some("w.test"), &doc_naming(&key()), START + 1)
        .unwrap();
    let account = store.account(DID).unwrap().unwrap();
    assert_eq!(store.account_status(&account).unwrap(), None);

    let (_, before) = store.event_range().unwrap().unwrap();
    store.deactivate(DID, START + 2).unwrap();
    // Twice is once.
    store.deactivate(DID, START + 3).unwrap();
    assert_eq!(
        store.account_status(&account).unwrap().as_deref(),
        Some(solarpds_store::DEACTIVATED)
    );
    let events = store.events_after(before, 10).unwrap();
    assert_eq!(events.len(), 1);
    let (header, body) = frame(&events[0].1);
    assert_eq!(text(header.get("t").unwrap()), "#account");
    assert_eq!(body.get("active"), Some(&Value::Bool(false)));
    assert_eq!(text(body.get("status").unwrap()), "deactivated");

    let record = post("app.bsky.feed.post", "x");
    let write = [RecordWrite::Create {
        collection: "app.bsky.feed.post",
        rkey: "3kaaaaaaaaaa2",
        record: &record,
    }];
    assert!(matches!(
        store.write(DID, &write, START + 4),
        Err(WriteError::Deactivated)
    ));

    let (_, before) = store.event_range().unwrap().unwrap();
    store.activate(DID, START + 5).unwrap();
    store.activate(DID, START + 6).unwrap();
    assert_eq!(store.account_status(&account).unwrap(), None);
    let events = store.events_after(before, 10).unwrap();
    let kinds: Vec<String> = events
        .iter()
        .map(|(_, bytes)| text(frame(bytes).0.get("t").unwrap()).to_owned())
        .collect();
    assert_eq!(kinds, ["#account", "#identity", "#sync"]);
    let (_, account_event) = frame(&events[0].1);
    assert_eq!(account_event.get("active"), Some(&Value::Bool(true)));
    assert_eq!(account_event.get("status"), None);
    let (_, identity) = frame(&events[1].1);
    assert_eq!(text(identity.get("handle").unwrap()), "w.test");
    // The #sync event's CAR holds the signed commit alone, at the revision
    // the repo stands at.
    let (_, sync) = frame(&events[2].1);
    assert_eq!(text(sync.get("rev").unwrap()), account.rev.to_string());
    let Some(Value::Bytes(car)) = sync.get("blocks") else {
        panic!("no blocks")
    };
    let mut reader = CarReader::new(car.as_slice()).unwrap();
    assert_eq!(reader.roots(), [account.commit]);
    let (cid, bytes) = reader.next().unwrap().unwrap();
    assert_eq!(cid, account.commit);
    Commit::decode(bytes)
        .unwrap()
        .verify(&key().public())
        .unwrap();
    assert!(reader.next().is_none());
    // And it takes writes again.
    store.write(DID, &write, START + 7).unwrap();
}

const FOLLOW: &str = "app.bsky.graph.follow";

/// A follow of an account, `filler` bytes longer than it has to be.
fn follow(whom: &str, filler: usize) -> Vec<u8> {
    let mut out = Vec::new();
    Encoder::new(&mut out)
        .map(3)
        .text("$type")
        .text(FOLLOW)
        .text("filler")
        .text(&"f".repeat(filler))
        .text("subject")
        .text(whom);
    out
}

/// The follows of a store, oldest first.
fn follows(store: &Store) -> Vec<String> {
    let paths = exported(store).into_keys();
    paths
        .filter_map(|path| Some(path.strip_prefix(FOLLOW)?.trim_matches('/').to_owned()))
        .collect()
}

/// Writes a follow that is to be the only one of its account.
fn follow_once(
    store: &Store,
    rkey: &str,
    record: &[u8],
    at: u64,
) -> Result<solarpds_store::Committed, WriteError> {
    let write = RecordWrite::Create {
        collection: FOLLOW,
        rkey,
        record,
    };
    let expect = Expect {
        is_only_one: true,
        ..Expect::default()
    };
    store.write_expecting(DID, &[write], at, &expect)
}

/// The older ones go in the commit that brings the new one, before it, and a relay finds
/// that commit good.
#[test]
fn a_new_follow_takes_the_place_of_older_ones() {
    let dir = TempDir::new("follows");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let made = store.create_account(DID, &key(), START).unwrap();
    let create = |rkey: &'static str, record: &'static [u8]| RecordWrite::Create {
        collection: FOLLOW,
        rkey,
        record,
    };
    let ann: &'static [u8] = Box::leak(follow("did:plc:ann", 0).into_boxed_slice());
    let ann_again: &'static [u8] = Box::leak(follow("did:plc:ann", 1).into_boxed_slice());
    let bo: &'static [u8] = Box::leak(follow("did:plc:bo", 0).into_boxed_slice());
    // Whoever does not ask for it gets both.
    let several = [create("a", ann), create("b", bo), create("c", ann_again)];
    let first = store.write(DID, &several, START + 1).unwrap();
    assert_eq!(follows(&store), ["a", "b", "c"]);

    let second = follow_once(&store, "d", ann, START + 2).unwrap();
    assert_eq!(follows(&store), ["b", "d"]);
    // The answer has the one record that was asked for, and the event all three.
    assert_eq!(second.records, [Some(Cid::of_drisl(ann))]);
    let path = |rkey: &str| format!("{FOLLOW}/{rkey}");
    let ops = [
        RepoOp::Delete {
            path: path("c"),
            prev: Cid::of_drisl(ann_again),
        },
        RepoOp::Delete {
            path: path("a"),
            prev: Cid::of_drisl(ann),
        },
        RepoOp::Create {
            path: path("d"),
            cid: Cid::of_drisl(ann),
        },
    ];
    assert_eq!(second.ops, ops);
    let events = store.events_after(made.seq.unwrap(), 100).unwrap();
    assert_eq!(events.len(), 2);
    let seq = |made: &solarpds_store::Committed| made.seq.unwrap();
    let start = {
        let events = store.events_after(0, 100).unwrap();
        let (_, frame) = events
            .iter()
            .find(|(n, _)| *n == made.seq.unwrap())
            .unwrap();
        check_commit_event(frame, seq(&made), &key(), None).0
    };
    let before = (start.rev, start.data);
    let (then, _) = check_commit_event(&events[0].1, seq(&first), &key(), Some(before));
    let (_, told) = check_commit_event(
        &events[1].1,
        seq(&second),
        &key(),
        Some((then.rev, then.data)),
    );
    assert_eq!(told, ops);

    // One at the very same place is refused as ever, and takes nothing with it.
    store
        .write(DID, &[create("e", ann_again)], START + 3)
        .unwrap();
    let refused = |rkey: &str, record: &[u8]| {
        let refused = follow_once(&store, rkey, record, START + 4).unwrap_err();
        assert_eq!(follows(&store), ["b", "d", "e"]);
        refused.to_string()
    };
    // And whoever asked for one write is told of that one, not of the second in a commit
    // that they know nothing of.
    assert_eq!(refused("e", ann), "write 0: a record already exists there");
    assert_eq!(refused("e/f", ann), "write 0: not a valid repo path");
    let away = Cid::of_raw(b"a picture");
    let mut shows = Vec::new();
    let mut e = Encoder::new(&mut shows);
    e.map(3).text("$type").text(FOLLOW).text("picture").map(4);
    e.text("ref").cid(&away).text("size").int(9);
    e.text("$type")
        .text("blob")
        .text("mimeType")
        .text("image/png");
    e.text("subject").text("did:plc:ann");
    assert_eq!(
        refused("f", &shows),
        format!("write 0: blob {away} is not here")
    );
}

/// The newest hundred are looked at, and no more than 256 KiB of them: an older one stays
/// beside the new one.
#[test]
fn a_follow_from_long_ago_is_not_looked_for() {
    let dir = TempDir::new("follows-from-long-ago");
    let store = Store::open(&dir.file("s.db")).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    let write = |rkey: &str, whom: &str, filler: usize, at: u64| {
        let record = follow(whom, filler);
        let write = RecordWrite::Create {
            collection: FOLLOW,
            rkey,
            record: &record,
        };
        store.write(DID, &[write], START + at).unwrap();
    };
    write("a", "did:plc:ann", 0, 1);
    write("b", "did:plc:bo", 0, 2);
    for n in 0..99 {
        write(&format!("c{n:02}"), &format!("did:plc:{n}"), 0, 3 + n);
    }
    // Bo's is the hundredth, and Ann's the one before it.
    follow_once(&store, "d", &follow("did:plc:bo", 0), START + 200).unwrap();
    let kept = follows(&store);
    assert!(!kept.contains(&"b".to_owned()) && kept.contains(&"d".to_owned()));
    follow_once(&store, "e", &follow("did:plc:ann", 0), START + 201).unwrap();
    assert!(follows(&store).contains(&"a".to_owned()));

    write("f", "did:plc:cy", 0, 202);
    write("g", "did:plc:dee", 100_000, 203);
    write("h", "did:plc:eve", 200_000, 204);
    follow_once(&store, "i", &follow("did:plc:cy", 0), START + 205).unwrap();
    follow_once(&store, "j", &follow("did:plc:dee", 0), START + 206).unwrap();
    let kept = follows(&store);
    assert!(kept.contains(&"f".to_owned()) && !kept.contains(&"g".to_owned()));
}
