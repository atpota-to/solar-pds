//! Review of the one place where `create-account --handle` throws keys away by itself, at
//! 08e9473: `Going::forgotten` in crates/cli/src/creating.rs, after a refusal. Its author
//! names what remains as a risk, and this shows it. Something between here and the directory
//! sends the operation twice and passes on that the second was refused (the reference refuses
//! what it has already), and the directory, or a cache before it, says 404 to the last look,
//! some seven seconds later. Then the command says "Nothing was published, and nothing is
//! kept of it", and the DID is public for good with its keys nowhere.
//!
//! Only the last look counts, also where the directory could not be asked at all in the ones
//! before it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
mod creating;

use common::TempDir;
use creating::{Directory, Get, Post};
use solarpds_store::Store;
use std::process::Command;

fn keys_are_kept(name: &str, gets: &[Get]) {
    let dir = TempDir::new(name);
    let directory = Directory::new();
    directory.next_posts(&[Post::JudgeAndSay(400)]);
    directory.next_gets(gets);
    let ran = Command::new(env!("CARGO_BIN_EXE_solarpds"))
        .current_dir(dir.file("."))
        .args(["create-account", "s.db", "--handle", "me.example.com"])
        .args(["--hostname", "pds.example.com", "--plc", &directory.url])
        .output()
        .unwrap();
    let said = String::from_utf8([ran.stdout, ran.stderr].concat()).unwrap();
    let did = directory.kept().remove(0).0;
    let is_here = Store::open(&dir.file("s.db"))
        .unwrap()
        .account(&did)
        .unwrap()
        .is_some();
    // Wherever in the store they are put.
    let kept: i64 = rusqlite::Connection::open(dir.file("s.db"))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM secret WHERE instr(name, ?1) OR instr(value, CAST(?1 AS BLOB))",
            [&did],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        is_here || kept > 0,
        "{did} is public, and its keys are thrown away: {said}"
    );
}

#[test]
fn a_directory_that_does_not_show_it_in_time() {
    keys_are_kept("r40-refused-missing", &[Get::Missing; 5]);
}

#[test]
fn a_directory_that_is_away_and_then_does_not_show_it() {
    let gets = [Get::Lose, Get::Say(502), Get::Lose, Get::Lose, Get::Missing];
    keys_are_kept("r40-refused-away", &gets);
}
