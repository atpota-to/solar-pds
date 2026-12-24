//! What a review of the looking at another server's repo found in the store: a write of
//! another process at the same moment, a disk that is full while the tables for it are
//! made, and a small file with very long names. Each failed once.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::{Repo, TempDir, record_bytes};
use rusqlite::Connection;
use solarpds_drisl::Cid;
use solarpds_store::{Differs, ImportError, ImportOptions, Stand, Store};
use solarpds_syntax::Tid;
use solarpds_testkit::run;
use std::collections::BTreeMap;
use std::process::Command;
use std::time::Duration;

const DID: &str = "did:plc:eeeeeeeeeeeeeeeeeeeeeeee";
const THERE: &str = "https://there.test";
/// Set in the process that is limited.
const LIMITED: &str = "SOLARPDS_LOOKING_LIMITED";
const NOW: u64 = 1_800_000_000_000_000;

fn stand(repo: &Repo) -> Stand {
    Stand {
        commit: repo.commit_cid,
        rev: repo.commit.rev,
    }
}

/// A store that has this repo, and knows that the other server has it as well.
fn has(db: &std::path::Path, repo: &Repo) -> Store {
    let mut store = Store::open(db).unwrap();
    let options = ImportOptions {
        deactivated: true,
        ..ImportOptions::default()
    };
    store.import_repo(&mut &repo.car()[..], &options).unwrap();
    store.set_signing_key(DID, &common::key()).unwrap();
    let who = store.account(DID).unwrap().unwrap();
    store.stands_elsewhere(&who, THERE, stand(repo)).unwrap();
    store
}

/// The same repo with some of it changed, a little later.
fn changed(one: &Repo) -> Repo {
    let mut all: BTreeMap<_, _> = one.records.clone();
    let paths: Vec<String> = all.keys().step_by(9).cloned().collect();
    for (n, path) in paths.into_iter().enumerate() {
        let bytes = record_bytes(&format!("changed {n}"));
        all.insert(path, (Cid::of_drisl(&bytes), bytes));
    }
    let rev = Tid::from_parts(one.commit.rev.timestamp_micros() + 5, 0).unwrap();
    Repo::from_records(DID, all, rev)
}

/// Another process has the store for a moment, as when somebody else posts. What is
/// noted of a server waits its turn as every other write does.
#[test]
fn what_is_noted_of_a_server_waits_its_turn() {
    let dir = TempDir::new("review36-lock");
    let db = dir.file("s.db");
    let store = has(&db, &Repo::build(DID, 20, 1));
    let who = store.account(DID).unwrap().unwrap();
    let other = Connection::open(&db).unwrap();
    other
        .execute_batch("BEGIN IMMEDIATE; UPDATE account SET rev = rev")
        .unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            other.execute_batch("COMMIT").unwrap();
        });
        assert_eq!(store.sending_elsewhere(&who, THERE).unwrap(), who.commit);
    });
}

fn limit(bytes: Option<u64>) {
    let to = bytes.map_or("unlimited".to_owned(), |bytes| bytes.to_string());
    let pid = std::process::id().to_string();
    let args = ["--pid", &pid, &format!("--fsize={to}:unlimited")];
    assert!(
        Command::new("prlimit")
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}

/// The disk is full at each page of what is made beside the store before it is looked at.
/// A limit on the size of files stands for that, in a process of its own.
#[test]
fn a_disk_that_was_full_for_the_tables_does_no_lasting_harm() {
    if std::env::var_os(LIMITED).is_none() {
        if Command::new("prlimit").arg("--version").output().is_err() {
            println!("there is no prlimit here");
            return;
        }
        let name = "a_disk_that_was_full_for_the_tables_does_no_lasting_harm";
        let line = format!("trap '' XFSZ; exec \"$0\" \"$@\" --exact {name} --nocapture");
        let ran = Command::new("sh")
            .args(["-c", &line])
            .args(run::words(std::env::current_exe().unwrap()))
            .env(LIMITED, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        let ill = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{said}\n{ill}");
        return;
    }
    let dir = TempDir::new("review36-full");
    let one = Repo::build(DID, 300, 3);
    let two = changed(&one);
    let (there, car) = (stand(&two), two.car());
    let mut failed = 0;
    for page in 0..12 {
        let store = has(&dir.file(&format!("s{page}.db")), &one);
        let who = store.account(DID).unwrap().unwrap();
        let look = || {
            let found = store.compare_repo(&who, THERE, there, &mut &car[..], None);
            found.map(|found| found.count(Differs::Both).unwrap())
        };
        limit(Some(page * 4096));
        let first = look();
        limit(None);
        failed += usize::from(first.is_err());
        store.activate(DID, NOW).unwrap();
        store.export_repo(DID, &mut Vec::new()).unwrap();
        store.deactivate(DID, NOW + 1).unwrap();
        assert!(look().unwrap() > 0, "page {page}, after {first:?}");
    }
    assert!(failed > 5, "{failed}");
}

/// A tree node has of each name only what the one before it does not begin with. So a
/// small file can have thousands of very long ones, and they are not all written down.
#[test]
fn a_small_file_with_very_long_names_is_refused() {
    let dir = TempDir::new("review36-names");
    let one = Repo::build(DID, 3, 1);
    let mut store = has(&dir.file("s.db"), &one);
    let collection = format!("a.{}.b", vec!["c".repeat(60); 4].join("."));
    let mut records = BTreeMap::new();
    let bytes = record_bytes("");
    let mut n = 0;
    while records.len() < 20_000 {
        n += 1;
        let path = format!("{collection}/{}{n:06}", "k".repeat(500));
        // Every 200th sits higher, for no node to be too wide.
        let layer = u32::from(records.len() % 200 == 199);
        if solarpds_mst::key_layer(path.as_bytes()) == layer {
            records.insert(path, (Cid::of_drisl(&bytes), bytes.clone()));
        }
    }
    let repo = Repo::from_records(DID, records, Tid::from_parts(NOW + 5, 0).unwrap());
    let mut all = vec![(repo.commit_cid, repo.commit_bytes.clone())];
    all.extend(repo.nodes.iter().cloned());
    all.push((Cid::of_drisl(&bytes), bytes));
    let car = common::car_of(&repo.commit_cid, &all);
    let who = store.account(DID).unwrap().unwrap();
    let looked = store.compare_repo(&who, THERE, stand(&repo), &mut &car[..], None);
    assert!(matches!(looked, Err(ImportError::TooMuchRepetition)));
    drop(looked);
    let options = ImportOptions {
        deactivated: true,
        ..ImportOptions::default()
    };
    let taken = store.replace_repo(&mut &car[..], &options);
    assert!(matches!(taken, Err(ImportError::TooMuchRepetition)));
}
