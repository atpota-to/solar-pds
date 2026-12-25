//! Second review of `create-account --handle`, at 4ff460e: what is given up with `--forget`
//! while a run is at work on it, at every moment of that run.
//!
//! The rule is in docs/identity.md: a run that has sent the operation, and ends without
//! having made the account, puts back what was given up meanwhile. The last test here goes
//! through all moments of such a run. It held then. The others failed, and hold since:
//!
//! - A run of which nothing went out put it back as well, after waiting for the directory
//!   to show what it never sent, and said that the DID may be public. In `Going::go_on` in
//!   crates/cli/src/creating.rs a `NotSent` ended the run only if the entry was still there
//!   to be forgotten. Now it ends the run that began it whatever became of the entry.
//! - A run that had sent it could not put it back while writes were closed, and ended with
//!   the only keys of a DID that is public. `Store::begin_account_again` asked for open
//!   writes, which `Store::keep_published_account` does not, for a reason that holds here
//!   too. Now neither does.
//! - Where an account of the DID was made in another way since, nothing is put back. The run
//!   said so of the key as if it were still kept, and printed a command that would give it
//!   up and that found nothing to give up. Now it looks first, and says that the key is gone.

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
use creating::{Directory, Get, Moment, Post};
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{PowerState, Store};
use std::net::TcpListener;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;

const NOW: u64 = 1_800_000_000_000_000;

fn solarpds(dir: &TempDir, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_solarpds"));
    command.current_dir(&dir.0).args(args);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

fn text(output: &Output) -> String {
    let both = [output.stdout.as_slice(), &output.stderr].concat();
    String::from_utf8(both).unwrap()
}

/// The command that makes the account.
fn begin(directory: &str) -> [&str; 8] {
    [
        "create-account",
        "s.db",
        "--handle",
        "me.example.com",
        "--hostname",
        "pds.example.com",
        "--plc",
        directory,
    ]
}

/// The one that is begun in this store.
fn begun(store: &Store) -> Vec<String> {
    let all = store.begun_accounts().unwrap();
    all.into_iter().map(|one| one.did).collect()
}

/// Whether the store has the key that this operation names for the repo of its DID, with an
/// entry of what was begun or with the account.
fn has_the_key(store: &Store, did: &str, op: &serde_json::Value) -> bool {
    let named = op["verificationMethods"]["atproto"].as_str().unwrap();
    let entries = store.begun_accounts().unwrap();
    let entry = entries.iter().find(|one| one.did == did);
    let account = store.account(did).unwrap();
    let key = account.and_then(|account| store.signing_key_public(&account).unwrap());
    entry.is_some_and(|one| one.signing.public().to_did_key() == named)
        || key.is_some_and(|key| key.to_did_key() == named)
}

/// Has it given up at this moment of a run, counted from 0, and `then` done after that.
fn given_up_at(
    dir: &TempDir,
    directory: &Directory,
    moment: usize,
    then: impl Fn(&Store, &str) + Send + Sync + 'static,
) {
    drop(Store::open(&dir.file("s.db")).unwrap());
    let db = dir.file("s.db");
    directory.at(move |n, _: Moment| {
        if n == moment {
            let store = Store::open(&db).unwrap();
            let did = begun(&store).remove(0);
            assert!(store.forget_begun_account(&did, false).unwrap());
            then(&store, &did);
        }
    });
}

/// The directory's address takes connections and lets them go again, so that not even the
/// first byte of the operation goes out. The first one is held until it was given up.
#[test]
fn what_never_went_out_stays_given_up() {
    let dir = TempDir::new("r41-never-sent");
    drop(Store::open(&dir.file("s.db")).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let (came, has_come) = mpsc::channel();
    let (go, may_go) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        for (n, one) in listener.incoming().enumerate() {
            if n == 0 {
                came.send(()).unwrap();
                may_go.recv().unwrap();
            }
            drop(one);
        }
    });
    let run = solarpds(&dir, &begin(&url)).spawn().unwrap();
    has_come.recv().unwrap();
    let store = Store::open(&dir.file("s.db")).unwrap();
    let did = begun(&store).remove(0);
    let mut give_up = solarpds(&dir, &["create-account", "s.db", "--forget", &did]);
    let given_up = give_up.output().unwrap();
    assert!(given_up.status.success(), "{}", text(&given_up));
    go.send(()).unwrap();
    let said = text(&run.wait_with_output().unwrap());
    assert!(
        begun(&store).is_empty() && !said.contains("may be public"),
        "{did} was given up, and nothing of it ever went out, yet it is back: {said}"
    );
}

/// The store is wound down after it was given up, while the run still waits.
#[test]
fn a_did_that_is_public_is_kept_again_while_writes_are_closed() {
    let dir = TempDir::new("r41-closed");
    let directory = Directory::new();
    directory.next_gets(&[Get::Missing; 5]);
    given_up_at(&dir, &directory, 0, |store, _| {
        store.set_power(PowerState::Asleep, None, NOW).unwrap();
    });
    let ran = solarpds(&dir, &begin(&directory.url)).output().unwrap();
    let store = Store::open(&dir.file("s.db")).unwrap();
    let (did, op) = directory.kept().remove(0);
    assert!(
        has_the_key(&store, &did, &op),
        "{did} is public and its keys are nowhere: {}",
        text(&ran)
    );
}

/// Whoever is told by `create-account <store> <did>` that `--forget` is a way on takes it,
/// and makes the account so. The run that comes back from the directory then has the key.
#[test]
fn what_is_said_of_a_key_that_is_gone_is_so() {
    let dir = TempDir::new("r41-by-hand");
    let directory = Directory::new();
    given_up_at(&dir, &directory, 0, |store, did| {
        let key = SigningKey::from_bytes(Curve::K256, &[8; 32]).unwrap();
        store.create_account(did, &key, NOW).unwrap();
    });
    let ran = solarpds(&dir, &begin(&directory.url)).output().unwrap();
    let said = text(&ran);
    assert!(!ran.status.success(), "{said}");
    assert!(said.contains("another signing key"), "{said}");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let (did, op) = directory.kept().remove(0);
    let is_said_to_be_kept = said.contains(&format!("--forget {did}"));
    assert_eq!(
        is_said_to_be_kept,
        has_the_key(&store, &did, &op),
        "that the key which {did} names is here, to be given up: {said}"
    );
}

/// Whenever it is given up in a run that has sent it: the store has the keys afterwards,
/// and what the run said of that is so.
#[test]
fn given_up_at_any_moment_of_a_run_that_sent_it() {
    // The operation, and five looks: each comes and is answered.
    let runs: Vec<_> = [Post::Judge, Post::JudgeAndLose, Post::JudgeAndSay(400)]
        .into_iter()
        .flat_map(|post| (0..12).map(move |moment| (post, moment)))
        .map(|(post, moment)| {
            std::thread::spawn(move || {
                let what = format!("{post:?}, given up at {moment}");
                let dir = TempDir::new(&format!("r41-moment-{post:?}-{moment}"));
                let directory = Directory::new();
                directory.next_posts(&[post]);
                directory.next_gets(&[Get::Missing; 5]);
                given_up_at(&dir, &directory, moment, |_, _| {});
                let ran = solarpds(&dir, &begin(&directory.url)).output().unwrap();
                let said = text(&ran);
                directory.at_no_moment();
                let store = Store::open(&dir.file("s.db")).unwrap();
                let (did, op) = directory.kept().remove(0);
                assert!(has_the_key(&store, &did, &op), "{what}: {said}");
                assert!(said.contains(&format!("{did} was given up")), "{what}");
                assert!(said.contains("is kept again"), "{what}: {said}");
                // And the next run finishes that one.
                let ran = solarpds(&dir, &begin(&directory.url)).output().unwrap();
                assert!(ran.status.success(), "{what}: {}", text(&ran));
                assert_eq!(directory.kept().len(), 1, "{what}");
                assert_eq!(store.account_dids().unwrap(), [did]);
                assert!(begun(&store).is_empty(), "{what}");
            })
        })
        .collect();
    for run in runs {
        run.join().unwrap();
    }
}
