//! Second review of `create-account --handle`, at 4ff460e: two DIDs that are begun for one
//! handle.
//!
//! docs/identity.md had it that there is never a second DID for a handle that has one
//! begun. `Store::begin_account` sees to that, and `Store::begin_account_again`, which came
//! with the mends, does not: where one is given up while a run is at work on it, and another
//! run begins one for the same handle, both are kept. Its comment says so, and the document
//! does by now.
//!
//! `Asked::create` in crates/cli/src/creating.rs knew nothing of it. It took the last of
//! them in the order of the DIDs, which is as good as any, and did not name the other. So
//! the run that ended with "Run this same command again in a few minutes, and it goes on
//! with <the one> and makes no other" was followed by one that, as often as not, published
//! the other for good, which may never have been sent before. Now it does nothing where
//! there are two, and names both.
//!
//! What is asked for here is only that the same command does what was said, or nothing.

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

/// Runs the command that makes the account. Gives what it said.
fn run(dir: &TempDir, directory: &Directory) -> String {
    let ran = Command::new(env!("CARGO_BIN_EXE_solarpds"))
        .current_dir(&dir.0)
        .args(["create-account", "s.db", "--handle", "me.example.com"])
        .args(["--hostname", "pds.example.com", "--plc", &directory.url])
        .output()
        .unwrap();
    String::from_utf8([ran.stdout, ran.stderr].concat()).unwrap()
}

/// The first run has its DID taken, and does not see it. It is given up meanwhile, and a
/// second run begins another, whose operation gets lost. Gives what goes wrong when the same
/// command is run once more, as the first said it should be.
fn round(n: usize) -> Result<(), String> {
    let dir = TempDir::new(&format!("r41-two-{n}"));
    let directory = Directory::new();
    drop(Store::open(&dir.file("s.db")).unwrap());
    let db = dir.file("s.db");
    // The first run is held in its first look until the second has begun another.
    let (sent, is_sent) = std::sync::mpsc::channel();
    let (go, may_go) = std::sync::mpsc::channel::<()>();
    let (sent, may_go) = (std::sync::Mutex::new(sent), std::sync::Mutex::new(may_go));
    directory.next_posts(&[Post::Judge, Post::Lose]);
    directory.next_gets(&[Get::Missing; 10]);
    directory.at(move |moment, _| {
        if moment == 1 {
            sent.lock().unwrap().send(()).unwrap();
            may_go.lock().unwrap().recv().unwrap();
        }
    });
    let (first, second) = std::thread::scope(|all| {
        let first = all.spawn(|| run(&dir, &directory));
        is_sent.recv().unwrap();
        directory.at_no_moment();
        let store = Store::open(&db).unwrap();
        let did = store.begun_accounts().unwrap().remove(0).did;
        assert!(store.forget_begun_account(&did, false).unwrap());
        // The directory answers one at a time, and the first is held in it.
        let second = all.spawn(|| run(&dir, &directory));
        while store.begun_accounts().unwrap().is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        go.send(()).unwrap();
        (first.join().unwrap(), second.join().unwrap())
    });
    let kept = directory.kept();
    assert_eq!(kept.len(), 1, "{first}\n{second}");
    let did = &kept[0].0;
    let goes_on = format!("it goes on with {did} and makes no other");
    assert!(first.contains(&goes_on), "{first}\n{second}");
    let begun = Store::open(&db).unwrap().begun_accounts().unwrap();
    assert_eq!(begun.len(), 2, "{first}\n{second}");
    let next = run(&dir, &directory);
    let public = directory.kept();
    if public.len() == 1 {
        return Ok(());
    }
    Err(format!(
        "it was said: {goes_on}. And then: {next}\npublic for the one handle: {} and {}",
        public[0].0, public[1].0
    ))
}

#[test]
fn the_same_command_goes_on_with_the_one_that_it_said() {
    // Which of the two comes last is chance, so there are several rounds.
    let rounds: Vec<_> = (0..8)
        .map(|n| std::thread::spawn(move || round(n)))
        .collect();
    let wrong: Vec<String> = rounds
        .into_iter()
        .filter_map(|round| round.join().unwrap().err())
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of 8 rounds, the first: {}",
        wrong.len(),
        wrong[0]
    );
}
