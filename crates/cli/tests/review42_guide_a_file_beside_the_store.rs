//! Review 42, the guide: `serve` where the store can be written in, and one of the two
//! files beside it only read.
//!
//! `Store::writable` asked SQLite whether the store is open for reading only, and only
//! then were the files looked at. SQLite says so of the store's own file alone. If it is
//! the `-wal` or the `-shm` that may not be written in, SQLite opens that one for
//! reading, and says that the store can be written in. So `serve` started, asked the
//! relay to come, answered `_health` and all that is read, and gave everybody who signed
//! in or posted a 500, which is what a server on a disk that is read-only did before
//! review 41. Now it begins a write, and ends at the start if it may not. A file that may
//! not even be read was told of at the start already.
//!
//! It is rare: SQLite gives both files the mode and the owner of the store. It takes
//! somebody who has copied all three by way of a disk that keeps neither, and has put
//! only the store right. Here one file is mounted read-only, which only root can do;
//! without it nothing is tried, and that is said.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::panic)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_store::Store;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_solarpds");
const SERVE: [&str; 4] = ["--hostname", "pds.example.com", "--listen", "127.0.0.1:0"];

#[test]
fn a_server_does_not_start_on_a_wal_that_it_may_only_read() {
    it_does_not_start("s.db-wal");
}

#[test]
fn nor_on_a_shm_that_it_may_only_read() {
    it_does_not_start("s.db-shm");
}

/// To find out, a write is begun. An import can have the lock for minutes, and a server
/// that is started again meanwhile does not wait for it.
#[test]
fn whoever_is_writing_keeps_no_server_waiting() {
    let dir = TempDir::new("review42-somebody-writes");
    let path = dir.file("s.db");
    drop(Store::open(&path).unwrap());
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let store = Store::open_existing(&path).unwrap();
    let began = Instant::now();
    assert!(store.writable().is_ok());
    assert!(began.elapsed() < Duration::from_secs(1));
}

fn it_does_not_start(beside: &str) {
    let dir = TempDir::new(&format!("review42-{beside}"));
    let path = dir.file("s.db");
    let path = path.to_str().unwrap();
    let made = Command::new(PROGRAM)
        .args(["create-account", path, "did:web:a.example.com"])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    // It has served before, and was ended as systemd ends it, which leaves both files.
    let mut before = Command::new(PROGRAM)
        .args(["serve", path])
        .args(SERVE)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut listening = [0; 9];
    let mut out = before.stdout.take().unwrap();
    out.read_exact(&mut listening).unwrap();
    before.kill().unwrap();
    before.wait().unwrap();

    let file = dir.file(beside);
    assert!(file.exists());
    let mut server = Command::new("unshare")
        .args(["-m", "sh", "-c"])
        .arg(
            "mount --make-rprivate / && mount --bind \"$1\" \"$1\" && \
             mount -o remount,bind,ro \"$1\" || exit 77; shift; exec \"$@\"",
        )
        .arg("sh")
        .arg(&file)
        .args([PROGRAM, "serve", path])
        .args(SERVE)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let ended = loop {
        if let Some(status) = server.try_wait().unwrap() {
            break status.code();
        }
        if started.elapsed() > Duration::from_secs(5) {
            server.kill().unwrap();
            server.wait().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if ended == Some(77) {
        eprintln!("nothing was tried: only root can have a file that is read-only");
        return;
    }
    let mut said = String::new();
    let (mut out, mut err) = (server.stdout.take().unwrap(), server.stderr.take().unwrap());
    out.read_to_string(&mut said).unwrap();
    err.read_to_string(&mut said).unwrap();
    assert_eq!(ended, Some(1), "it goes on, and can keep nothing: {said}");
    assert!(said.contains(beside), "the file is not named: {said}");
}
