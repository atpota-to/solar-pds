//! Review of `create-account --forget` as it is at 08e9473, where it comes while another
//! run is still at work on that DID. A run takes up to a minute and a half without a word,
//! and one for another handle meanwhile prints the command that gives the first one's DID
//! up, as "begun here before and not finished".
//!
//! The run that is at work does not see it. The directory takes the operation and shows it
//! late, and the run ends with "Nothing is lost: this store has the keys of <did> and its
//! first operation. Run this same command again": `Going::waits` in
//! crates/cli/src/creating.rs says that without looking. The keys are gone from the store,
//! and with the run that says so they are gone for good, though it had them to the last.
//! The same command again makes a second DID.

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
use creating::{Directory, Get};
use solarpds_store::Store;
use std::process::{Command, Output};

fn text(output: &Output) -> String {
    let both = [output.stdout.as_slice(), &output.stderr].concat();
    String::from_utf8(both).unwrap()
}

#[test]
fn a_run_does_not_say_that_the_keys_are_here_when_they_are_not() {
    let dir = TempDir::new("r40-meanwhile");
    let directory = Directory::new();
    let folder = dir.file(".");
    // While the operation is on its way to the directory.
    directory.at(move |n, _| {
        if n == 0 {
            let store = Store::open(&folder.join("s.db")).unwrap();
            let did = store.begun_accounts().unwrap().remove(0).did;
            let gone = Command::new(env!("CARGO_BIN_EXE_solarpds"))
                .current_dir(&folder)
                .args(["create-account", "s.db", "--forget", &did])
                .output()
                .unwrap();
            assert!(gone.status.success(), "{}", text(&gone));
        }
    });
    // Longer than it is waited for.
    directory.next_gets(&[Get::Missing; 5]);
    let ran = Command::new(env!("CARGO_BIN_EXE_solarpds"))
        .current_dir(dir.file("."))
        .args(["create-account", "s.db", "--handle", "me.example.com"])
        .args(["--hostname", "pds.example.com", "--plc", &directory.url])
        .output()
        .unwrap();
    let said = text(&ran);
    let did = directory.kept().remove(0).0;
    let store = Store::open(&dir.file("s.db")).unwrap();
    let is_here = store.account(&did).unwrap().is_some()
        || store
            .begun_accounts()
            .unwrap()
            .iter()
            .any(|one| one.did == did);
    assert!(
        is_here || !said.contains("this store has the keys of"),
        "{did} is public, its keys are nowhere, and the run says: {said}"
    );
}
