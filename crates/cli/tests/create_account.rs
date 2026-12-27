//! `create-account --handle` with the program itself, killed wherever it can be: at each
//! step that a stand-in directory sees, and at instants spread over a whole run. Whatever
//! was done, the store has the keys of every DID that the directory has, and the same
//! command brings it to one DID with its account.
//!
//! A killed process is not a power cut: what it wrote is with the kernel. That what is
//! kept is on the disk before anything is sent is left to SQLite, `synchronous=FULL`.
//!
//! What the command does with a directory that lags or loses its answers is tested
//! beside `src/creating.rs`, where nothing has to be waited for.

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
use solarpds_store::Store;
use solarpds_testkit::run;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HANDLE: &str = "me.example.com";

/// The command, for a store in this folder.
fn command(dir: &TempDir, directory: &Directory) -> Command {
    let mut command = run::command(env!("CARGO_BIN_EXE_solarpds"));
    command
        .args(["create-account", "s.db", "--handle", HANDLE])
        .args(["--hostname", "pds.example.com", "--plc", &directory.url])
        .current_dir(dir.file("."))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn text(output: &Output) -> String {
    let both = [output.stdout.as_slice(), &output.stderr].concat();
    String::from_utf8(both).unwrap()
}

/// Runs it, and kills it at this moment, if it gets there. Says whether it did.
fn killed_at(dir: &TempDir, directory: &Directory, moment: usize) -> bool {
    let running: Arc<Mutex<Option<Child>>> = Arc::default();
    let was_killed = Arc::new(Mutex::new(false));
    let (its, killed) = (running.clone(), was_killed.clone());
    // Locked until the child is there to be killed.
    let mut locked = running.lock().unwrap();
    directory.at(move |n, _| {
        if n == moment
            && let Some(child) = its.lock().unwrap().as_mut()
        {
            child.kill().unwrap();
            child.wait().unwrap();
            *killed.lock().unwrap() = true;
        }
    });
    *locked = Some(command(dir, directory).spawn().unwrap());
    drop(locked);
    loop {
        let ended = running.lock().unwrap().as_mut().unwrap().try_wait();
        if ended.unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    directory.at_no_moment();
    *was_killed.lock().unwrap()
}

/// That the keys of every DID that the directory has are here: with an account, or with
/// one that is begun.
fn nothing_is_lost(dir: &TempDir, directory: &Directory, when: &str) {
    let kept = directory.kept();
    assert!(kept.len() <= 1, "{when}: {kept:?}");
    let Some((did, op)) = kept.first() else {
        return;
    };
    let store = Store::open(&dir.file("s.db")).unwrap();
    let begun = store.begun_accounts().unwrap();
    let key = match store.account(did).unwrap() {
        Some(account) => {
            assert!(begun.is_empty(), "{when}: {begun:?}");
            assert_eq!(account.handle.as_deref(), Some(HANDLE), "{when}");
            assert!(store.did_doc(&account).unwrap().is_some(), "{when}");
            assert!(store.spaces_on(&account).unwrap(), "{when}");
            store.signing_key_public(&account).unwrap().unwrap()
        }
        None => {
            assert_eq!(
                begun.len(),
                1,
                "{when}: {did} is public, and its keys are gone"
            );
            assert_eq!(begun[0].did, *did, "{when}");
            begun[0].signing.public()
        }
    };
    let published = op["verificationMethods"]["atproto"].as_str().unwrap();
    assert_eq!(published, key.to_did_key(), "{when}");
}

/// Runs it as often as it takes, and looks at what there is in the end.
fn finishes(dir: &TempDir, directory: &Directory, when: &str) {
    let last = command(dir, directory).output().unwrap();
    let said = text(&last);
    assert!(
        last.status.success() || said.contains("is here already with the handle"),
        "{when}: {said}"
    );
    nothing_is_lost(dir, directory, when);
    let kept = directory.kept();
    assert_eq!(kept.len(), 1, "{when}");
    let store = Store::open(&dir.file("s.db")).unwrap();
    assert_eq!(store.account_dids().unwrap(), [kept[0].0.clone()], "{when}");
}

#[test]
fn killed_at_every_step_it_goes_on_with_the_same_did() {
    // The first run has four: the operation, and the look at what came of it, each when it
    // comes and when it is done. A run that goes on may have two more, for the look before.
    for first in 0..4 {
        for second in 0..6 {
            let when = format!("killed at {first}, then at {second}");
            let dir = TempDir::new(&format!("create-killed-{first}-{second}"));
            let directory = Directory::new();
            assert!(killed_at(&dir, &directory, first), "{when}");
            nothing_is_lost(&dir, &directory, &when);
            let begun = Store::open(&dir.file("s.db"))
                .unwrap()
                .begun_accounts()
                .unwrap();
            assert_eq!(begun.len(), 1, "{when}");
            killed_at(&dir, &directory, second);
            nothing_is_lost(&dir, &directory, &when);
            finishes(&dir, &directory, &when);
            assert_eq!(directory.kept()[0].0, begun[0].did, "{when}");
        }
    }
}

/// Between the steps that the directory sees there are those of the store. Where each
/// falls depends on the machine, and what has to hold does not.
#[test]
fn killed_at_any_instant_it_loses_nothing() {
    for round in 0..60u64 {
        let when = format!("round {round}");
        let dir = TempDir::new(&format!("create-instant-{round}"));
        let directory = Directory::new();
        for run in 0..3 {
            let mut child = command(&dir, &directory).spawn().unwrap();
            std::thread::sleep(Duration::from_micros(400 * (round + 7 * run)));
            child.kill().unwrap();
            child.wait().unwrap();
            nothing_is_lost(&dir, &directory, &when);
        }
        finishes(&dir, &directory, &when);
    }
}

#[test]
fn several_runs_at_once_make_one_did() {
    for round in 0..8 {
        let dir = TempDir::new(&format!("create-at-once-{round}"));
        let directory = Directory::new();
        let runs: Vec<Child> = (0..4)
            .map(|_| command(&dir, &directory).spawn().unwrap())
            .collect();
        let mut made = 0;
        for run in runs {
            let ended = run.wait_with_output().unwrap();
            let said = text(&ended);
            if ended.status.success() {
                assert!(said.contains(&directory.kept()[0].0), "{said}");
                made += 1;
            } else {
                assert!(said.contains("is here already with the handle"), "{said}");
            }
        }
        assert!(made > 0);
        finishes(&dir, &directory, "at once");
    }
}

/// One 404 more than none: what used to leave a DID without its keys.
#[test]
fn a_directory_that_shows_it_a_little_later_is_waited_for() {
    let dir = TempDir::new("create-lag");
    let directory = Directory::new();
    directory.next_gets(&[Get::Missing]);
    let made = command(&dir, &directory).output().unwrap();
    let said = text(&made);
    assert!(made.status.success(), "{said}");
    finishes(&dir, &directory, "lag");
    assert_eq!(directory.came().len(), 1);
    // Whoever waits is told what for.
    let did = &directory.kept()[0].0;
    let begins = format!("{did} is begun for {HANDLE}, and its keys are kept here.");
    assert!(said.starts_with(&begins), "{said}");
    let waits = format!("\nwaiting for the PLC directory to show what was sent for {did}\n");
    assert!(said.contains(&waits), "{said}");
}

/// What another run left is named to whoever makes another account.
#[test]
fn what_was_begun_before_is_named_to_whoever_begins_another() {
    let dir = TempDir::new("create-named");
    let directory = Directory::new();
    assert!(killed_at(&dir, &directory, 0));
    directory.next_posts(&[Post::Judge]);
    let begun = Store::open(&dir.file("s.db"))
        .unwrap()
        .begun_accounts()
        .unwrap()
        .remove(0);
    let other = run::command(env!("CARGO_BIN_EXE_solarpds"))
        .args(["create-account", "s.db", "--handle", "you.example.com"])
        .args(["--hostname", "pds.example.com", "--plc", &directory.url])
        .current_dir(dir.file("."))
        .output()
        .unwrap();
    let said = text(&other);
    assert!(other.status.success(), "{said}");
    assert!(
        said.contains(&format!("{}, for {HANDLE}", begun.did)),
        "{said}"
    );
    assert!(said.contains("another run is at work on it"), "{said}");
    assert!(
        said.contains(&format!(
            "`solarpds create-account s.db --handle {HANDLE} --hostname pds.example.com --plc {}`",
            directory.url
        )),
        "{said}"
    );
    let gone = run::command(env!("CARGO_BIN_EXE_solarpds"))
        .args(["create-account", "s.db", "--forget", &begun.did])
        .current_dir(dir.file("."))
        .output()
        .unwrap();
    assert!(gone.status.success(), "{}", text(&gone));
    assert!(text(&gone).contains("is given up"), "{}", text(&gone));
    let store = Store::open(&dir.file("s.db")).unwrap();
    assert!(store.begun_accounts().unwrap().is_empty());
}

/// That the moments are the ones that the kills are named after.
#[test]
fn a_first_run_has_four_moments() {
    let dir = TempDir::new("create-moments");
    let directory = Directory::new();
    let seen: Arc<Mutex<Vec<Moment>>> = Arc::default();
    let its = seen.clone();
    directory.at(move |_, moment| its.lock().unwrap().push(moment));
    assert!(command(&dir, &directory).output().unwrap().status.success());
    let two = [Moment::Come, Moment::Done];
    assert_eq!(*seen.lock().unwrap(), [two, two].concat());
}
