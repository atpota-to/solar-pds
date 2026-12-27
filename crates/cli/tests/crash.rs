//! Killing a write at any moment leaves a whole repo whose event log agrees
//! with it.
//!
//! The process is killed outright, as by a crash or the kernel's
//! out-of-memory killer. A power cut is a different and harder test: it can
//! lose what the disk had not yet written. That is left to SQLite's own
//! testing of `synchronous=FULL`, and to the board.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_drisl::{Cid, Value};
use solarpds_mst::{MemoryStore, Visit, WalkOptions, walk};
use solarpds_repo::{CarReader, Commit, PublicKey};
use solarpds_store::Store;
use solarpds_testkit::Rng;
use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, Stdio};
use std::time::Duration;

const DID: &str = "did:plc:crashcrashcrash222222222";

fn program() -> Command {
    match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    }
}

fn frame(bytes: &[u8]) -> (Value, Value) {
    let split = (1..bytes.len().min(64))
        .find(|&n| Value::decode(&bytes[..n]).is_ok())
        .unwrap();
    (
        Value::decode(&bytes[..split]).unwrap(),
        Value::decode(&bytes[split..]).unwrap(),
    )
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::Text(t)) => t.clone(),
        other => panic!("{other:?}"),
    }
}

/// Everything that must agree after a crash. Returns how many commits the
/// log holds.
fn check(dir: &TempDir, key: &PublicKey) -> usize {
    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let account = store.account(DID).unwrap().unwrap();

    // The export is a whole repo, signed, and holds the tree's nodes and
    // nothing more.
    let mut car = Vec::new();
    store.export_repo(DID, &mut car).unwrap();
    let reader = CarReader::new(&car).unwrap();
    assert_eq!(reader.roots(), &[account.commit]);
    let mut held = MemoryStore::new();
    let mut blocks = 0;
    for block in reader {
        let (cid, data) = block.unwrap();
        assert!(cid.matches(data));
        held.put(cid, data.to_vec());
        blocks += 1;
    }
    let commit = Commit::decode(held.bytes(&account.commit).unwrap()).unwrap();
    commit.verify(key).unwrap();
    assert_eq!((commit.rev, commit.data), (account.rev, account.data));
    let mut leaves = BTreeMap::new();
    let mut nodes = BTreeSet::new();
    walk(&mut held, &commit.data, WalkOptions::default(), |visit| {
        match visit {
            Visit::Node { cid, .. } => {
                nodes.insert(*cid);
            }
            Visit::Leaf { key, value } => {
                leaves.insert(String::from_utf8(key.to_vec()).unwrap(), *value);
            }
        }
        true
    })
    .unwrap();
    // The commit, each node and each record, and nothing else.
    let records: BTreeSet<Cid> = leaves.values().copied().collect();
    assert_eq!(blocks, 1 + nodes.len() + leaves.len());
    assert!(records.iter().all(|cid| held.bytes(cid).is_some()));
    // The record table holds exactly what the tree names.
    for (path, cid) in &leaves {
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
    let (_, stored_records) = store.counts().unwrap();
    assert_eq!(stored_records as usize, leaves.len());

    // The log: commits in an unbroken chain, ending at the head.
    let mut previous: Option<String> = None;
    let mut last_commit = None;
    let mut commits = 0;
    let mut after = 0;
    loop {
        let events = store.events_after(after, 500).unwrap();
        if events.is_empty() {
            break;
        }
        for (seq, bytes) in events {
            assert!(seq > after);
            after = seq;
            let (header, body) = frame(&bytes);
            if text(header.get("t")) != "#commit" {
                continue;
            }
            let rev = text(body.get("rev"));
            match (&previous, body.get("since")) {
                (None, Some(Value::Null)) => {}
                (Some(prev), since) => assert_eq!(&text(since), prev, "seq {seq}"),
                (None, other) => panic!("{other:?}"),
            }
            previous = Some(rev);
            last_commit = body.get("commit").cloned();
            commits += 1;
        }
    }
    assert_eq!(
        last_commit,
        Some(Value::Link(account.commit.as_bytes().to_vec()))
    );
    assert_eq!(previous, Some(account.rev.to_string()));
    commits
}

#[test]
fn a_write_killed_at_any_moment_leaves_a_whole_repo() {
    let dir = TempDir::new("crash");
    let made = program()
        .current_dir(&dir.0)
        .args(["create-account", "s.db", DID])
        .output()
        .unwrap();
    assert!(made.status.success());
    let out = String::from_utf8(made.stdout).unwrap();
    let key = out
        .lines()
        .find_map(|l| l.strip_prefix("signing key "))
        .unwrap();
    let key = PublicKey::from_did_key(key).unwrap();
    std::fs::write(
        dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"written, perhaps"}"#,
    )
    .unwrap();

    // How long a whole write takes here, which under emulation is many
    // times what it is on the machine itself. Kills are spread over that.
    let mut existing: Vec<String> = Vec::new();
    let mut longest = Duration::ZERO;
    for n in 0..3 {
        let rkey = format!("timed{n}");
        let began = std::time::Instant::now();
        let done = program()
            .current_dir(&dir.0)
            .args([
                "write",
                "s.db",
                DID,
                "create",
                "app.bsky.feed.post",
                &rkey,
                "post.json",
            ])
            .output()
            .unwrap();
        assert!(done.status.success());
        longest = longest.max(began.elapsed());
        existing.push(rkey);
    }
    let mut spread = u64::try_from(longest.as_micros()).unwrap().max(1000) * 6 / 5;
    let mut rng = Rng::new(0x6b69_6c6c);
    let mut commits = check(&dir, &key);
    let (mut killed_with_effect, mut killed_without) = (0, 0);
    for n in 0..120 {
        let rkey = format!("k{n}");
        let mut args = vec!["write", "s.db", DID];
        let target;
        if existing.is_empty() || rng.chance(2, 3) {
            args.extend(["create", "app.bsky.feed.post", &rkey, "post.json"]);
            target = rkey.clone();
        } else {
            target = existing[rng.index(existing.len())].clone();
            args.extend(["delete", "app.bsky.feed.post"]);
            args.push(&target);
        }
        let mut child = program()
            .current_dir(&dir.0)
            .args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_micros(rng.below(spread)));
        let _ = child.kill();
        let _ = child.wait();
        let now = check(&dir, &key);
        // The write happened or it did not; never half of it.
        assert!(now == commits || now == commits + 1, "{commits} then {now}");
        // The computer may be busier by now than it was for the first three, so how late
        // the kills come follows what came of the last.
        if now > commits {
            spread = (spread * 19 / 20).max(1000);
            killed_with_effect += 1;
            if args[3] == "create" {
                existing.push(target);
            } else {
                existing.retain(|k| *k != target);
            }
        } else {
            spread = spread * 21 / 20;
            killed_without += 1;
        }
        commits = now;
    }
    // Both outcomes happened, or the timing of the kills taught nothing.
    assert!(
        killed_with_effect > 5 && killed_without > 5,
        "{killed_with_effect} writes went in, {killed_without} did not"
    );
}
