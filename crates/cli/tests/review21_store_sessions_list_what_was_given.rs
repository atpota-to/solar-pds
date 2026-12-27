//! Review of 2af7278. What is said here was so there, and is mended since.
//!
//! docs/oauth.md says that `https://<hostname>/account/apps` shows of each app
//! "what each asked for and was given", and that `solarpds sessions` is "the
//! same from the command line". The command prints what the app asked for and
//! not what it was given. For an app that asks by the name of a permission
//! set those are not the same thing: what it may do is what the set held on
//! the day it was approved, which the session keeps "whatever becomes of the
//! set", and which is written down nowhere but in the store.
//!
//! The page cuts what was given to 400 characters
//! (`crates/server/src/oauth/pages/apps.rs`, `SCOPES_SHOWN`) because "the
//! command line has all of it". It does not, so there is nowhere the owner
//! can see all of what an app may do.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{Approved, Change, NewSession, Store};
use std::process::Command;

const DID: &str = "did:plc:oooooooooooooooooooooooo";
const ASKED: &str = "atproto include:com.example.app.authBasic";
const GIVEN: &str = "atproto repo:com.example.app.note rpc:com.example.app.getNotes?aud=*";

/// The command to run the program with, as in the other tests.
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

/// What `sessions list` prints for one app that asked for a set.
fn listed(name: &str) -> String {
    let dir = TempDir::new(name);
    let store = Store::open(&dir.file("s.db")).unwrap();
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = u64::try_from(since.unwrap().as_micros()).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[7; 32]).unwrap();
    store.create_account(DID, &key, now).unwrap();
    let account = store.account(DID).unwrap().unwrap();
    store.set_account_password(&account, false, now).unwrap();
    let hash = store.account_password_hash(&account).unwrap().unwrap();
    let new = NewSession {
        client_id: "https://app.example.com/client.json",
        client_key: None,
        dpop_jkt: None,
        asked: ASKED,
        scope: GIVEN,
        redirect_uri: "https://app.example.com/back",
        challenge: &"c".repeat(43),
        refreshes: true,
        expires: now + 24 * 3600 * 1_000_000,
    };
    let approved = store.approve(&account, &hash, &new, now).unwrap();
    let Approved::Made(id) = approved else {
        panic!("{approved:?}");
    };
    store
        .turn(&id, |code| Change::Move {
            generation: 1,
            brought: 0,
            jkt: "t".into(),
            refreshed: now,
            expires: code.expires,
            key_checked: None,
        })
        .unwrap();
    let output = program()
        .current_dir(&dir.0)
        .args(["sessions", "s.db", DID, "list"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn the_list_says_what_each_app_was_given() {
    let said = listed("review21-store-given");
    for scope in GIVEN.split(' ') {
        assert!(said.contains(scope), "no {scope} in:\n{said}");
    }
}

#[test]
fn the_list_says_what_each_app_asked_for() {
    let said = listed("review21-store-asked");
    assert!(said.contains(ASKED), "{said}");
    assert!(said.contains("https://app.example.com/client.json"));
}
