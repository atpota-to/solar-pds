//! A repo that is taken in over itself while an export of it goes on.
//!
//! The commit is the same afterwards, but every block has the last revision, which an export
//! that has gone on past a write takes for newer than what it is to send. It must end rather
//! than leave them out of a file that looks whole.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod goes_on_support;

use common::TempDir;
use goes_on_support::{DID, Held, START, finish, gone, key, make_posts};
use rusqlite::Connection;
use solarpds_store::{Error, ImportOptions, Store};

/// What is done after the repo was taken in, before the export goes on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    Nothing,
    Activated,
    WrittenTo,
}

/// Begins an export, writes to the account if `is_followed`, then puts its repo in the place
/// of itself over another connection, as the command line and a tool that brings an account
/// do, and has the export go on. Returns how it ended, what it holds and what it should.
fn taken_in_again(is_followed: bool, then: Then) -> (Result<(), Error>, Vec<u8>, Held) {
    let dir = TempDir::new(&format!("same-again-{is_followed}-{then:?}"));
    let path = dir.file("a.db");
    let store = Store::open(&path).unwrap();
    store.create_account(DID, &key(), START).unwrap();
    make_posts(&store, 0..200, 200, START + 1, &|n| format!("post {n}"));
    let account = store.account(DID).unwrap().unwrap();
    let due = Held::due(&Connection::open(&path).unwrap(), DID, None);
    let mut export = store.export_start(&account, None);
    let mut out = Vec::new();
    assert!(store.export_next(&mut export, &mut out, 500).unwrap());
    if is_followed {
        store.write(DID, &[gone("00041")], START + 2).unwrap();
        assert!(store.export_next(&mut export, &mut out, 500).unwrap());
    }

    let mut car = Vec::new();
    store.export_repo(DID, &mut car).unwrap();
    store.deactivate(DID, START + 3).unwrap();
    let mut other = Store::open(&path).unwrap();
    let head = store.account(DID).unwrap().unwrap().commit;
    let options = ImportOptions {
        deactivated: true,
        ..ImportOptions::default()
    };
    other.replace_repo(&mut car.as_slice(), &options).unwrap();
    if then != Then::Nothing {
        other.activate(DID, START + 4).unwrap();
    }
    // Nothing that can be seen of it is another.
    assert_eq!(store.account(DID).unwrap().unwrap().commit, head);
    if then == Then::WrittenTo {
        store.write(DID, &[gone("00042")], START + 5).unwrap();
    }
    let ended = finish(&store, &mut export, &mut out, 500);
    (ended, out, due)
}

#[test]
fn it_ends_if_it_has_gone_on_past_a_write() {
    for then in [Then::Nothing, Then::Activated, Then::WrittenTo] {
        let (ended, _, _) = taken_in_again(true, then);
        assert!(matches!(ended, Err(Error::Changed)), "{then:?}: {ended:?}");
    }
}

/// Without a write since it began every block still belongs to it, and it goes on. So it does
/// past a write after that.
#[test]
fn it_goes_on_if_it_has_not() {
    for then in [Then::Nothing, Then::Activated, Then::WrittenTo] {
        let (ended, out, due) = taken_in_again(false, then);
        ended.unwrap();
        Held::of(&out).assert_is(&due, &format!("{then:?}"));
    }
}
