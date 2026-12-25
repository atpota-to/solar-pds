//! Review of an entry of an account that was begun which does not read, as when the store's
//! file is damaged, at 08e9473. `Store::begun_accounts` reads all of them and gives none if
//! one is broken, and both forms of `create-account` begin with it. So nobody can be given an
//! account with a new DID any more, whatever the handle, and `--forget`, the one command
//! that takes an entry away, is stopped by the entry that it is given. What is said does not
//! name the DID.
//!
//! And `--forget` says that it was done without looking whether it was (`give_up` in
//! crates/cli/src/creating.rs drops what `forget_begun_account` answers): of an entry under
//! another name than its DID it says that the keys are gone, and they are there. An account
//! that another run finished in the same moment would be said to be given up, too.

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
use creating::{Directory, Post};
use solarpds_store::Store;
use std::process::{Command, Output};

fn run(dir: &TempDir, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_solarpds"));
    command.current_dir(dir.file(".")).args(args);
    command.output().unwrap()
}

fn text(output: &Output) -> String {
    let both = [output.stdout.as_slice(), &output.stderr].concat();
    String::from_utf8(both).unwrap()
}

fn create(dir: &TempDir, directory: &Directory, handle: &str) -> Output {
    let host = ["--hostname", "pds.example.com", "--plc", &directory.url];
    let args = [&["create-account", "s.db", "--handle", handle][..], &host].concat();
    run(dir, &args)
}

/// A store with one that is begun, and its DID.
fn begun(name: &str) -> (TempDir, Directory, String) {
    let dir = TempDir::new(name);
    let directory = Directory::new();
    directory.next_posts(&[Post::Lose]);
    assert!(!create(&dir, &directory, "me.example.com").status.success());
    let store = Store::open(&dir.file("s.db")).unwrap();
    let did = store.begun_accounts().unwrap().remove(0).did;
    (dir, directory, did)
}

/// Changes the store's file behind its back.
fn change(dir: &TempDir, sql: &str) {
    let conn = rusqlite::Connection::open(dir.file("s.db")).unwrap();
    assert_eq!(conn.execute(sql, []).unwrap(), 1);
}

#[test]
fn one_that_does_not_read_stops_nobody_else() {
    let (dir, directory, _) = begun("r40-damaged-others");
    change(
        &dir,
        "UPDATE secret SET value = substr(value, 1, 40) WHERE name LIKE 'begun-account:%'",
    );
    let other = create(&dir, &directory, "you.example.com");
    assert!(other.status.success(), "{}", text(&other));
}

#[test]
fn one_that_does_not_read_can_be_given_up() {
    let (dir, _, did) = begun("r40-damaged-forget");
    change(
        &dir,
        "UPDATE secret SET value = substr(value, 1, 40) WHERE name LIKE 'begun-account:%'",
    );
    let gone = run(&dir, &["create-account", "s.db", "--forget", &did]);
    assert!(gone.status.success(), "{}", text(&gone));
}

#[test]
fn what_is_said_to_be_given_up_is() {
    let (dir, _, did) = begun("r40-damaged-name");
    change(
        &dir,
        "UPDATE secret SET name = 'begun-account:did:plc:aaaaaaaaaaaaaaaaaaaaaaaa'
         WHERE name LIKE 'begun-account:%'",
    );
    let gone = text(&run(&dir, &["create-account", "s.db", "--forget", &did]));
    let store = Store::open(&dir.file("s.db")).unwrap();
    assert!(
        store.begun_accounts().unwrap().is_empty() || !gone.contains("its keys are gone"),
        "{gone}"
    );
}
