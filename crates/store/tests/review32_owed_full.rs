//! The disk is full at any write that a move or the word of it makes: the store
//! stays whole, what is owed is what every row says, and once there is room again
//! everything can be done. A limit to how large a file may be stands in for the
//! disk, in a process of its own.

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
use solarpds_store::PowerState;
use solarpds_store::space::Outcome;
use solarpds_syntax as SyntaxCrate;
use solarpds_testkit::{Rng, run};
use space_support::{START, check_whole};
use std::process::Command;

/// Set in the process that is limited.
const LIMITED: &str = "SOLARPDS_OWED_LIMITED";

/// How large a file may be from now on that this process writes.
fn limit(bytes: Option<usize>) {
    let to = bytes.map_or("unlimited".into(), |b| b.to_string());
    let done = Command::new("prlimit")
        .args([
            "--pid",
            &std::process::id().to_string(),
            &format!("--fsize={to}:unlimited"),
        ])
        .status()
        .unwrap();
    assert!(done.success());
}

#[test]
fn a_disk_that_is_full_at_any_write_leaves_everything_whole_and_told_later() {
    if std::env::var_os(LIMITED).is_none() {
        if Command::new("prlimit").arg("--version").output().is_err() {
            println!("there is no prlimit here");
            return;
        }
        let this = std::env::current_exe().unwrap();
        let name = "a_disk_that_is_full_at_any_write_leaves_everything_whole_and_told_later";
        let line = format!("trap '' XFSZ; exec \"$0\" \"$@\" --exact {name} --nocapture");
        let done = Command::new("sh")
            .args(["-c", &line])
            .args(run::words(this))
            .env(LIMITED, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&done.stdout);
        println!("{}", said.lines().last().unwrap_or_default());
        assert!(
            done.status.success(),
            "{said}\n{}",
            String::from_utf8_lossy(&done.stderr)
        );
        return;
    }
    let seeds: u64 = std::env::var("SEEDS").map_or(2, |n| n.parse().unwrap());
    let mut failed = 0;
    for seed in 0..seeds {
        let dir = TempDir::new(&format!("owed-full-{seed}"));
        let db = dir.file("s.db");
        let store = StoreCrate::Store::open(&db).unwrap();
        for who in [acts::ALICE, acts::BOB] {
            space_support::account(&store, who, true);
        }
        drop(store);
        let mut rng = Rng::new(7_000 + seed);
        let (mut kept, mut now) = (Vec::new(), START);
        for _ in 0..25 {
            let program = Program::open(&db);
            for _ in 0..30 {
                now += rng.below(3_000_000);
                program.act(rng.next_u64(), now, &mut kept);
            }
            program
                .store
                .set_power(PowerState::Awake, None, now)
                .unwrap();
            let conn = Connection::open(&db).unwrap();
            let mut tail = Vec::new();
            for _ in 0..6 {
                conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                    .unwrap();
                now += 1_000_000;
                limit(Some(rng.below(14) as usize * 4120 + 100));
                let act = rng.next_u64();
                let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    program.act(act, now, &mut kept)
                }));
                limit(None);
                let said = said.unwrap_or_else(|e| {
                    format!(
                        "panic: {} {:?}",
                        Program::what(act),
                        e.downcast_ref::<String>()
                    )
                });
                failed += u32::from(said.contains("disk I/O error"));
                tail.push(said);
                check_whole(&conn);
                let faults = program.faults();
                assert!(faults.is_empty(), "{tail:#?} {faults:?}");
                if program.store.power().unwrap().state.writes_open() {
                    let there = every_row(&conn);
                    assert_eq!(Program::open(&db).owed(), there, "{tail:#?}");
                    let mine = program.owed();
                    // What was told and could not be written down is owed by its row,
                    // and not said again by the program that remembers it.
                    assert!(mine.1.iter().all(|r| there.1.contains(r)));
                    assert!(mine.0.iter().all(|r| there.0.contains(r)));
                }
            }
            // All is told, by the program that went through that.
            program
                .store
                .set_power(PowerState::Awake, None, now)
                .unwrap();
            // What it had only remembered to have told is told again after a start.
            for program in [&program, &Program::open(&db)] {
                for owed in program.store.space_owed(usize::MAX).unwrap() {
                    program
                        .store
                        .space_outcome(&owed, Outcome::Told, now)
                        .unwrap();
                }
                let left = program.store.space_owed(usize::MAX).unwrap();
                assert!(left.is_empty(), "{tail:#?}\n{left:?}");
            }
            assert_eq!(every_row(&conn), Default::default(), "{tail:#?}");
        }
    }
    assert!(failed > 20, "{failed}");
}
