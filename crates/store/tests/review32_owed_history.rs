//! Long histories of everything that writes in the tables of spaces, after
//! each step of which what the store finds to be owed is what a look at every
//! row finds, asked past the indexes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "review32_owed_acts/mod.rs"]
mod acts;
mod common;
#[path = "review32_owed_acts/rows.rs"]
mod rows;
mod space_support;

use acts::Program;
use common::TempDir;
use rows::{every_row, only};
use rusqlite::Connection;
use solarpds_drisl as Drisl;
use solarpds_space as SpaceCrate;
use solarpds_store as StoreCrate;
use solarpds_syntax as SyntaxCrate;
use solarpds_testkit::Rng;
use space_support::START;

/// Whether there are tables for spaces yet.
fn made(conn: &Connection) -> bool {
    conn.prepare("SELECT 1 FROM sqlite_master WHERE name = 'space_repo'")
        .unwrap()
        .exists([])
        .unwrap()
}

#[test]
fn what_is_owed_by_the_indexes_is_what_every_row_says() {
    let steps: u64 = std::env::var("STEPS").map_or(400, |n| n.parse().unwrap());
    let seeds: u64 = std::env::var("SEEDS").map_or(4, |n| n.parse().unwrap());
    let mut most = (0, 0);
    for seed in 0..seeds {
        let dir = TempDir::new(&format!("owed-history-{seed}"));
        let db = dir.file("s.db");
        let store = StoreCrate::Store::open(&db).unwrap();
        for who in [acts::ALICE, acts::BOB] {
            space_support::account(&store, who, true);
        }
        drop(store);
        let conn = Connection::open(&db).unwrap();
        let mut rng = Rng::new(seed);
        let mut program = Program::open(&db);
        let mut kept = Vec::new();
        let mut now = START;
        let mut said = Vec::new();
        for _ in 0..steps {
            now += match rng.below(20) {
                0 => rng.below(20 * 60 * 1_000_000),
                _ => rng.below(3_000_000),
            };
            if rng.chance(1, 25) {
                program = Program::open(&db);
                said.push("started again".into());
            }
            let done = program.act(rng.next_u64(), now, &mut kept);
            said.push(done);
            if !made(&conn) {
                continue;
            }
            // Nothing may be told while the store takes no writes.
            let asleep = !program.store.power().unwrap().state.writes_open();
            let there = if asleep {
                Default::default()
            } else {
                every_row(&conn)
            };
            // As a server that has just started, which remembers nothing.
            let found = Program::open(&db).owed();
            let tail = said.len().saturating_sub(30);
            assert_eq!(found, there, "seed {seed}\n{}", said[tail..].join("\n"));
            // One that runs may know that more was told, or that a registration
            // was renewed, and never of more that is owed.
            let (repos, listeners) = program.owed();
            assert!(
                repos.iter().all(|repo| there.0.contains(repo)),
                "{repos:?} {there:?}"
            );
            assert!(
                listeners.iter().all(|row| there.1.contains(row)),
                "{listeners:?} {there:?}"
            );
            most = (most.0.max(there.0.len()), most.1.max(there.1.len()));
        }
        space_support::check_whole(&conn);
        let faults = program.faults();
        assert!(faults.is_empty(), "seed {seed}: {faults:?}");
    }
    println!("at most owed: {most:?}");
    assert!(most.0 > 3 && most.1 > 0);
}
