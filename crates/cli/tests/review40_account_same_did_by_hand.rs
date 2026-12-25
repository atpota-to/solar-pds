//! Review of what other commands do with a DID that `create-account --handle` has begun,
//! as they are at 08e9473. `create-account <store> <did>` takes it: it makes an account of
//! that DID with a new key of its own, though the store has the key that the DID's
//! operation names, and says nothing of that.
//!
//! The command that was begun is not stopped by the account either. `Going::go_on` in
//! crates/cli/src/creating.rs looks for an account with the handle, not for one with the
//! DID, so it sends the operation, which makes the DID public for good, and only then finds
//! that the account cannot be made. No command brings the two together any more: the
//! account signs with a key that the DID does not name, and the only way out that is
//! printed is `--forget`, which deletes the key that it does name.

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

#[test]
fn a_did_that_is_begun_is_not_taken_by_the_plain_command() {
    let dir = TempDir::new("r40-by-hand");
    let directory = Directory::new();
    let begin = [
        "create-account",
        "s.db",
        "--handle",
        "me.example.com",
        "--hostname",
        "pds.example.com",
        "--plc",
        &directory.url,
    ];
    // The operation gets lost, so that nothing is public yet.
    directory.next_posts(&[Post::Lose]);
    let first = run(&dir, &begin);
    assert!(!first.status.success(), "{}", text(&first));
    let store = Store::open(&dir.file("s.db")).unwrap();
    let begun = store.begun_accounts().unwrap().remove(0);

    let by_hand = text(&run(&dir, &["create-account", "s.db", &begun.did]));
    let again = text(&run(&dir, &begin));

    // Whichever of the two is refused, what is public has to have an account that can
    // answer for it, or nothing is to be public.
    let kept = directory.kept();
    let Some((did, _)) = kept.first() else {
        return;
    };
    let account = store.account(did).unwrap().unwrap();
    assert_eq!(
        store.signing_key_public(&account).unwrap(),
        Some(begun.signing.public()),
        "{did} is public with a key that its account does not sign with.\n         create-account <did> said: {by_hand}\ngoing on said: {again}"
    );
}
