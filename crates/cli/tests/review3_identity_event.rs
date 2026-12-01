//! Review of step 3: a new handle or DID document is never announced.
//!
//! `solarpds identity` stores a new handle and document, and the firehose
//! says nothing: `#identity` is written only when an account is created.
//! Relays and app views cache identities and look again when they see an
//! `#identity` event; the reference PDS sequences one on every handle
//! change (`sequenceIdentity`). Here the network keeps the old handle.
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
use solarpds_drisl::Value;
use solarpds_store::Store;
use std::process::{Command, Output};

const DID: &str = "did:plc:hhhhhhhhhhhhhhhhhhhhhhhh";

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

fn kind(frame: &[u8]) -> String {
    let split = (1..frame.len().min(64))
        .find(|&n| Value::decode(&frame[..n]).is_ok())
        .unwrap();
    match Value::decode(&frame[..split]).unwrap().get("t") {
        Some(Value::Text(t)) => t.clone(),
        other => format!("{other:?}"),
    }
}

#[test]
fn a_new_handle_is_announced_on_the_firehose() {
    let dir = TempDir::new("review3-identity-event");
    let made = solarpds(&dir, &["create-account", "s.db", DID]);
    assert!(made.status.success(), "{made:?}");
    let out = String::from_utf8(made.stdout).unwrap();
    let key = out
        .lines()
        .find_map(|l| l.strip_prefix("signing key did:key:"))
        .unwrap()
        .to_owned();
    let doc = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://alice.test"],
            "verificationMethod":[{{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}",
              "publicKeyMultibase":"{key}"}}],
            "service":[{{"id":"#atproto_pds","type":"AtprotoPersonalDataServer",
              "serviceEndpoint":"https://pds.test"}}]}}"##
    );
    std::fs::write(dir.file("doc.json"), doc).unwrap();

    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let (_, before) = store.event_range().unwrap().unwrap();
    drop(store);
    let done = solarpds(&dir, &["identity", "s.db", "doc.json"]);
    assert!(done.status.success(), "{done:?}");

    let store = Store::open_existing(&dir.file("s.db")).unwrap();
    let after: Vec<String> = store
        .events_after(before, 100)
        .unwrap()
        .iter()
        .map(|(_, frame)| kind(frame))
        .collect();
    assert!(
        after.iter().any(|t| t == "#identity"),
        "the account is now alice.test, and the firehose said: {after:?}"
    );
}
