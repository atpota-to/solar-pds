//! What came of telling somebody is written without waiting for the disk, and
//! whatever is written after it is waited for again: also when the disk is full
//! at the very end of it, and when it is asked for inside something else.
//!
//! A limit to how large a file may be stands in for the disk, in a process of
//! its own.

use super::*;
use crate::space::{Owed, SpaceWrite};
use solarpds_repo::{Curve, SigningKey, plc};
use solarpds_syntax::RepoPath;
use solarpds_testkit::run;
use std::process::Command;

/// Set in the process that is limited.
const LIMITED: &str = "SOLARPDS_LEVEL_LIMITED";

/// How large a file may be from now on that this process writes.
fn limit(to: &str) {
    let done = Command::new("prlimit")
        .args(["--pid", &std::process::id().to_string()])
        .arg(format!("--fsize={to}:unlimited"))
        .status()
        .unwrap();
    assert!(done.success());
}

/// How long the store waits for what it commits: 2 is until it is on the disk.
fn waits(store: &Store) -> i64 {
    let level = store
        .conn
        .query_row("PRAGMA synchronous", [], |row| row.get(0));
    level.unwrap()
}

#[test]
fn whatever_is_written_after_an_answer_that_found_no_room_is_waited_for() {
    if std::env::var_os(LIMITED).is_none() {
        if Command::new("prlimit").arg("--version").output().is_err() {
            println!("there is no prlimit here");
            return;
        }
        let name = std::thread::current().name().unwrap().to_owned();
        let done = Command::new("sh")
            .args(["-c", "trap '' XFSZ; exec \"$0\" \"$@\" --nocapture"])
            .args(run::words(std::env::current_exe().unwrap()))
            .args(["--exact", &name])
            .env(LIMITED, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&done.stdout);
        let why = String::from_utf8_lossy(&done.stderr);
        assert!(
            done.status.success() && said.contains("1 passed"),
            "{said}\n{why}"
        );
        return;
    }
    let dir = std::env::temp_dir().join(format!("told-level-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(&dir.join("s.db")).unwrap();
    let start = 1_790_000_000_000_000;
    let (did, kem) = ("did:web:ann.test", [7; 32]);
    let key = SigningKey::from_bytes(Curve::K256, &kem).unwrap();
    let state = plc::State::new(Vec::new(), &key.public(), "ann.test", "https://pds.test");
    let public = SigningKey::from_bytes(Curve::P256, &kem).unwrap().public();
    let mut doc = Vec::new();
    assert!(plc::document(did, &state.with_method("atproto_kem", &public)).encode(&mut doc));
    store
        .keep_published_account(did, &key, Some(&kem), None, &doc, start)
        .unwrap();
    let ann = store.account(did).unwrap().unwrap();
    let space = SpaceRef::new("at:space/did:web:far.test/com.example.group/room").unwrap();
    // {"$type": "com.example.note"}
    let record = b"\xa1\x65$type\x70com.example.note";
    let write = |n: u64| {
        let path = format!("com.example.note/{n}");
        let writes = [SpaceWrite::Put {
            path: RepoPath::new(&path).unwrap(),
            record,
        }];
        store.space_write(&ann, space, &writes, start + n)
    };
    write(1).unwrap().unwrap();
    let owed: Owed = store.space_owed(1).unwrap().remove(0);
    let mut failed = 0;
    for (n, room) in [0, 32, 4_000, 4_200, 8_000, 8_300, 12_000]
        .into_iter()
        .enumerate()
    {
        for outcome in [Outcome::Again, Outcome::GivenUp, Outcome::Told] {
            store
                .conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                .unwrap();
            limit(&room.to_string());
            let done = store.space_outcome(&owed, outcome, start);
            let then = write(100 + n as u64);
            limit("unlimited");
            failed += u32::from(done.is_err());
            assert_eq!(
                waits(&store),
                2,
                "{room} bytes, {outcome:?}: {done:?} {then:?}"
            );
        }
        store
            .conn
            .execute("UPDATE space_repo SET told = NULL", [])
            .unwrap();
    }
    assert!(failed > 3, "{failed}");
    // Inside something else it cannot be done, and nothing is left of having
    // tried.
    let inside = store.snapshot(|store| store.space_outcome(&owed, Outcome::Told, start));
    assert!(inside.is_err());
    assert_eq!(waits(&store), 2);
    store.space_outcome(&owed, Outcome::Told, start).unwrap();
    assert_eq!(waits(&store), 2);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}
