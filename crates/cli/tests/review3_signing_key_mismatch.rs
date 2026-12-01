//! Review of step 3: `signing-key` takes any key, even one the account's
//! stored DID document contradicts.
//!
//! The store holds the account's DID document (`identity` checked that its
//! `#atproto` key verifies the current commit). `signing-key` replaces the
//! signing key without comparing it with that document, and `write` then
//! signs commits that every relay refuses (indigo's `VerifyCommitObject`
//! checks the signature against the DID document's key and fails the
//! commit, lenient mode or not). The owner is told the write succeeded.
//! Worse, after one such write `identity` refuses the account's real
//! document, because the current commit no longer verifies with it.
//!
//! Changed from the reviewer's to run the program through
//! `SOLARPDS_TEST_RUNNER`, as the other command-line tests do, so that it
//! also runs under emulation for ARM.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use std::process::{Command, Output};

const DID: &str = "did:plc:mmmmmmmmmmmmmmmmmmmmmmmm";

/// The command to run the program with: under the emulator that
/// `SOLARPDS_TEST_RUNNER` names, when the tests are built for another
/// processor.
fn program() -> Command {
    match std::env::var("SOLARPDS_TEST_RUNNER") {
        Ok(runner) if !runner.trim().is_empty() => {
            let mut words = runner.split_whitespace();
            let mut command = Command::new(words.next().unwrap());
            command.args(words).arg(env!("CARGO_BIN_EXE_solarpds"));
            command
        }
        _ => Command::new(env!("CARGO_BIN_EXE_solarpds")),
    }
}

fn solarpds(dir: &TempDir, args: &[&str]) -> Output {
    program().current_dir(&dir.0).args(args).output().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn a_key_the_stored_document_does_not_name_does_not_sign_commits() {
    let dir = TempDir::new("review3-key-mismatch");
    let made = solarpds(&dir, &["create-account", "s.db", DID]);
    assert!(made.status.success(), "{}", text(&made));
    let key = text(&made)
        .lines()
        .find_map(|l| l.strip_prefix("signing key did:key:"))
        .unwrap()
        .to_owned();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://m.test"],
            "verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}",
              "publicKeyMultibase":"{key}"}}],
            "service":[{{"id":"#atproto_pds","type":"AtprotoPersonalDataServer",
              "serviceEndpoint":"https://pds.test"}}]}}"##
    );
    std::fs::write(dir.file("doc.json"), doc).unwrap();
    let identity = solarpds(&dir, &["identity", "s.db", "doc.json"]);
    assert!(identity.status.success(), "{}", text(&identity));

    // A different key: a typo, the old host's key, another account's.
    std::fs::write(dir.file("other.key"), "k256:".to_owned() + &"5a".repeat(32)).unwrap();
    let set = solarpds(&dir, &["signing-key", "s.db", DID, "other.key"]);
    std::fs::write(
        dir.file("post.json"),
        r#"{"$type":"app.bsky.feed.post","text":"signed by whom?"}"#,
    )
    .unwrap();
    let wrote = solarpds(
        &dir,
        &[
            "write",
            "s.db",
            DID,
            "create",
            "app.bsky.feed.post",
            "post.json",
        ],
    );
    assert!(
        !(set.status.success() && wrote.status.success()),
        "a commit was signed with a key the account's DID document does not list, and the \
         owner was told it worked:\n{}\n{}",
        text(&set),
        text(&wrote)
    );
}
