//! The power is cut at each write that a move or the word of it makes: what is
//! found afterwards is whole, what is owed is what every row says, and the same
//! thing done once more ends where it would have.
//!
//! The write-ahead log is only added to while it is not checkpointed. So what
//! the disk has after a cut is the file as it was and a beginning of the log.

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
use solarpds_syntax as SyntaxCrate;
use solarpds_testkit::Rng;
use space_support::{START, check_whole, everything};
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn wal(db: &Path) -> PathBuf {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    wal.into()
}

/// What is done, by its number in [`Program::act`], and whether it ends the
/// same however often it is begun: a revision is only given once.
const CUT: [(u64, bool); 9] = [
    (12, false),
    (20, true),
    (21, true),
    (24, true),
    (25, false),
    (26, true),
    (27, false),
    (30, false),
    (33, false),
];

#[test]
fn a_cut_at_any_write_leaves_everything_whole_and_is_made_good() {
    let seeds: u64 = std::env::var("SEEDS").map_or(3, |n| n.parse().unwrap());
    let (mut cuts, mut between) = (0, 0);
    for seed in 0..seeds {
        let dir = TempDir::new(&format!("owed-cut-{seed}"));
        let (db, was, cut) = (dir.file("s.db"), dir.file("was.db"), dir.file("cut.db"));
        let store = StoreCrate::Store::open(&db).unwrap();
        for who in [acts::ALICE, acts::BOB] {
            space_support::account(&store, who, true);
        }
        drop(store);
        let mut rng = Rng::new(1_000 + seed);
        let (mut kept, mut now) = (Vec::new(), START);
        for _ in 0..12 {
            let program = Program::open(&db);
            for _ in 0..60 {
                now += rng.below(3_000_000);
                program.act(rng.next_u64(), now, &mut kept);
            }
            program
                .store
                .set_power(PowerState::Awake, None, now)
                .unwrap();
            let (what, same) = CUT[rng.index(CUT.len())];
            // A number that says to do that.
            let act = (0..)
                .map(|_| rng.next_u64())
                .find(|act| Program::what(*act) == what)
                .unwrap();
            // Nobody else has it open, so the log is empty now.
            drop(program);
            let conn = Connection::open(&db).unwrap();
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                .unwrap();
            std::fs::copy(&db, &was).unwrap();
            let program = Program::open(&db);
            now += 1_000_000;
            let said = program.act(act, now, &mut kept.clone());
            let log = std::fs::read(wal(&db)).unwrap_or_default();
            let ended = everything(&conn, true);
            let mut states = Vec::new();
            for end in (32..=log.len()).step_by(24 + 4096) {
                std::fs::copy(&was, &cut).unwrap();
                // With a piece of the next frame, as a cut leaves it.
                let torn = (end + 700).min(log.len());
                std::fs::write(wal(&cut), &log[..torn]).unwrap();
                // The store writes nothing private to a log that others can read.
                std::fs::set_permissions(wal(&cut), Permissions::from_mode(0o600)).unwrap();
                let after = Program::open(&cut);
                let there = Connection::open(&cut).unwrap();
                check_whole(&there);
                assert!(after.faults().is_empty(), "{said}: {:?}", after.faults());
                assert_eq!(after.owed(), every_row(&there), "{said}");
                let state = everything(&there, true);
                if states.last() != Some(&state) {
                    states.push(state);
                }
                let again = after.act(act, now, &mut kept.clone());
                check_whole(&there);
                assert!(after.faults().is_empty(), "{said}: {:?}", after.faults());
                if same {
                    let now = everything(&there, true);
                    let more: Vec<_> = now.iter().filter(|row| !ended.contains(row)).collect();
                    let less: Vec<_> = ended.iter().filter(|row| !now.contains(row)).collect();
                    assert!(
                        more.is_empty() && less.is_empty(),
                        "{said}, then {again}, cut at {end} of {}\nmore: {more:?}\nless: {less:?}",
                        log.len()
                    );
                }
                cuts += 1;
                drop((after, there));
                let _ = std::fs::remove_file(wal(&cut));
            }
            between += states.len().saturating_sub(2);
        }
    }
    println!("{cuts} cuts, {between} of what they left neither the beginning nor the end");
    assert!(cuts > 100 && between > 0);
}
