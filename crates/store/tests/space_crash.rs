//! Killing a program that writes to spaces, at any moment, loses nothing it
//! had been told was done, and leaves nothing half done: the tables
//! themselves, a repo and its digest and log, a space and its writer, a blob
//! and what holds it.
//!
//! The writer is this very test program, started again and killed outright. A
//! power cut is a different and harder test: see the crash test of the
//! command line.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use rusqlite::Connection;
use solarpds_drisl::Cid;
use solarpds_store::Store;
use solarpds_store::space::{Outcome, SpaceWrite};
use solarpds_testkit::Rng;
use space_support::{
    ALICE, FAR, PERSONAL, START, account, check_whole, host, number, on_disk, path, record, space,
    uri,
};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Tells the program that it is the writer: the store, a seed, and how many
/// commits to make.
const WRITER: &str = "SOLARPDS_SPACE_WRITER";

const PICTURES: [&[u8]; 3] = [b"one", b"two", b"three"];

fn spaces() -> [String; 3] {
    [uri(FAR, "one"), uri(FAR, "two"), uri(ALICE, "own")]
}

/// This program again, as the writer.
fn writer(db: &Path, seed: u64, commits: u64) -> Command {
    let this = std::env::current_exe().unwrap();
    let mut command = match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(this);
            command
        }
        _ => Command::new(this),
    };
    command
        .args(["--exact", "the_writer", "--nocapture"])
        .env(WRITER, format!("{seed} {commits} {}", db.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

/// Not a test of its own: what the test below starts. Says the space and the
/// revision of each commit once it is done.
#[test]
fn the_writer() {
    let Ok(told) = std::env::var(WRITER) else {
        return;
    };
    let mut told = told.splitn(3, ' ');
    let mut rng = Rng::new(told.next().unwrap().parse().unwrap());
    let commits: u64 = told.next().unwrap().parse().unwrap();
    let db = Path::new(told.next().unwrap()).to_owned();
    let store = Store::open_existing(&db).unwrap();
    let alice = store.account(ALICE).unwrap().unwrap();
    let spaces = spaces();
    let mut out = std::io::stdout();
    let mut done = 0;
    while done < commits {
        let mut which = rng.index(3);
        let hosted = store.hosted_space(space(&spaces[2])).unwrap().is_some();
        if which == 2 && !hosted {
            // There are no tables to make the space in before the first write
            // to another.
            if store.has_spaces().unwrap() {
                host(&db, &alice, &spaces[2], PERSONAL);
            } else {
                which = 0;
            }
        }
        let target = space(&spaces[which]);
        let committed = if rng.chance(1, 12) {
            store.space_clear(&alice, target, &|_| true, START).unwrap()
        } else {
            let made: Vec<(String, Vec<u8>)> = (0..1 + rng.index(8))
                .map(|_| {
                    let picture = PICTURES[rng.index(3)];
                    let shown = [(Cid::of_raw(picture), "image/png", picture.len())];
                    let shown = &shown[..rng.index(2)];
                    let text = "x".repeat(rng.index(6_000));
                    (
                        format!("com.example.note/{}", rng.below(12)),
                        record("com.example.note", &text, shown),
                    )
                })
                .collect();
            let writes: Vec<SpaceWrite<'_>> = made
                .iter()
                .map(|(at, record)| {
                    let path = path(at);
                    if rng.chance(1, 3) {
                        SpaceWrite::Delete {
                            path,
                            or_nothing: true,
                        }
                    } else {
                        SpaceWrite::Put { path, record }
                    }
                })
                .collect();
            store.space_write(&alice, target, &writes, START).unwrap()
        };
        if let Some(committed) = committed {
            // In one piece: half a line would be half a number.
            let line = format!("\ncommit {which} {}\n", number(committed.rev));
            out.write_all(line.as_bytes()).unwrap();
            out.flush().unwrap();
            done += 1;
        }
        for owed in store.space_owed(2).unwrap() {
            if rng.chance(1, 2) {
                store.space_outcome(&owed, Outcome::Told, START).unwrap();
            }
        }
    }
}

/// A store with an account and its pictures, and no tables for spaces.
fn fresh(db: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        let _ = std::fs::remove_file(name);
    }
    let store = Store::open(db).unwrap();
    let alice = account(&store, ALICE, true);
    take_in(&store, &alice);
}

fn take_in(store: &Store, alice: &solarpds_store::Account) {
    for picture in PICTURES {
        store
            .upload_blob(alice, &mut &picture[..], "image/png", 1 << 60)
            .unwrap();
    }
}

/// Everything that must agree after a crash. Returns each repo's revision.
fn check(db: &Path) -> BTreeMap<usize, i64> {
    let conn = Connection::open(db).unwrap();
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    let tables = count("SELECT count(*) FROM sqlite_schema WHERE name LIKE 'space%'");
    if count("SELECT count(*) FROM module") == 0 {
        assert_eq!(tables, 0, "tables without their version");
        return BTreeMap::new();
    }
    check_whole(&conn);
    let mut revs = BTreeMap::new();
    for (which, uri) in spaces().iter().enumerate() {
        // This looks at the digest, the count of the log and the links.
        let Some(repo) = on_disk(&conn, ALICE, uri) else {
            continue;
        };
        revs.insert(which, repo.rev);
        // The log is whole since the repo was last empty, so it makes the
        // records from nothing.
        let mut at: BTreeMap<&str, Cid> = BTreeMap::new();
        for (_, _, path, cid, prev) in &repo.ops {
            assert_eq!(at.get(path.as_str()), prev.as_ref());
            match cid {
                Some(cid) => at.insert(path, *cid),
                None => at.remove(path.as_str()),
            };
        }
        let records: BTreeMap<&str, Cid> = repo
            .records
            .iter()
            .map(|(path, (cid, _))| (path.as_str(), *cid))
            .collect();
        assert_eq!(at, records);
        let newest = repo.ops.last().map(|op| op.0).or(repo.floor);
        assert_eq!(newest, Some(repo.rev));
        if which == 2 {
            // Its space heard of it in the same commit.
            assert_eq!(repo.told, Some(repo.rev));
            let (repo_rev, data, space_rev, own): (i64, Vec<u8>, i64, i64) = conn
                .query_row(
                    "SELECT w.repo_rev, w.data, w.space_rev, s.rev
                     FROM space_writer w JOIN space s ON s.id = w.space WHERE s.uri = ?1",
                    [uri],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            assert_eq!((repo_rev, data), (repo.rev, repo.data));
            assert_eq!(space_rev, own);
        }
    }
    revs
}

#[test]
fn a_writer_killed_at_any_moment_loses_nothing_that_was_done_and_leaves_nothing_half_done() {
    let dir = TempDir::new("space-crash");
    let db = dir.file("s.db");
    // How long the first commit takes here, which makes the tables, and how
    // long forty do, from the start of the program. Kills are spread over the
    // one with a new store, and over the other with one that has been written
    // to. The first is so short that it is kept to what the machine does as it
    // goes along.
    let [mut first, forty] = [1, 40].map(|commits| {
        fresh(&db);
        let began = Instant::now();
        assert!(writer(&db, 1, commits).status().unwrap().success());
        let took = began.elapsed();
        check(&db);
        u64::try_from(took.as_micros()).unwrap().max(100)
    });

    let mut rng = Rng::new(0x5b61_6365);
    let mut before = BTreeMap::new();
    let (mut unheard, mut heard, mut none) = (0, 0, 0);
    for round in 0..120u64 {
        let new = round % 4 == 0;
        if new {
            fresh(&db);
            before.clear();
        }
        let mut child = writer(&db, round + 2, u64::MAX).spawn().unwrap();
        let out = child.stdout.take().unwrap();
        std::thread::sleep(Duration::from_micros(rng.below(if new {
            first
        } else {
            forty
        })));
        child.kill().unwrap();
        child.wait().unwrap();
        // What it had been told was done, by the last it said of each.
        let mut acknowledged: BTreeMap<usize, i64> = before.clone();
        let mut any = false;
        for line in BufReader::new(out).lines() {
            let line = line.unwrap();
            let mut words = line.split(' ');
            if words.next() != Some("commit") {
                continue;
            }
            let which = words.next().unwrap().parse().unwrap();
            let rev = words.next().unwrap().parse().unwrap();
            acknowledged.insert(which, rev);
            any = true;
        }
        let now = check(&db);
        let mut ahead = 0;
        for which in 0..3 {
            let (said, there) = (acknowledged.get(&which), now.get(&which));
            assert!(
                there >= said,
                "round {round}: {there:?} on disk, {said:?} said"
            );
            ahead += usize::from(there > said);
        }
        // At most the one commit it was making went in without its knowing.
        assert!(ahead <= 1, "round {round}: {acknowledged:?} then {now:?}");
        if new {
            first = if any { first * 2 / 3 } else { first * 4 / 3 }.max(100);
        }
        unheard += ahead;
        heard += usize::from(any);
        none += usize::from(!any);
        before = now;
    }
    // Kills came before the first commit and in between, or their timing
    // taught nothing. That one falls between a commit and the word of it is
    // rare, and is allowed and not asked for.
    assert!(
        heard > 20 && none > 5,
        "{heard} rounds with commits, {none} without, {unheard} unheard of"
    );
}
