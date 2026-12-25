//! Review 41, the guide: `serve` on a store that was moved to another disk, which the
//! service may not write on.
//!
//! The guide says to name such a disk in the service file (`ReadWritePaths=`), and that
//! without it the server says that the store cannot be opened, and "Read-only file
//! system". That held only for a store with nothing beside it. A server that `systemctl
//! stop` has ended leaves its `-wal` and `-shm` files, and they come along with the
//! folder. SQLite then opens the store for reading only, and `serve` took that: it
//! listened, asked the relay to come, answered `_health`, and gave everybody who signed
//! in or posted a 500. systemd called it active, and the log said nothing until somebody
//! had tried.
//!
//! A server that cannot write ends with those same words now, whatever is beside the
//! store, and also where the store is one that an older program left, which has to be
//! written in before it is open. A command that only reads still can. Only root can have
//! a disk that is read-only, so without it nothing is tried here, and that is said.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_solarpds");

/// The program with these arguments, for which the folder is one that nobody can write
/// in.
fn where_nothing_can_be_written(folder: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("unshare");
    command.args(["-m", "sh", "-c"]).arg(
        "mount --make-rprivate / && mount --bind \"$1\" \"$1\" && \
         mount -o remount,bind,ro \"$1\" || exit 77; shift; exec \"$@\"",
    );
    command.arg("sh").arg(folder).arg(PROGRAM).args(args);
    command
}

const SERVE: [&str; 4] = ["--hostname", "pds.example.com", "--listen", "127.0.0.1:0"];

#[test]
fn a_server_that_cannot_write_in_its_store_does_not_start() {
    it_does_not_start("review41-closed-disk", false);
}

#[test]
fn nor_does_one_that_has_to_bring_its_store_up_to_date_first() {
    it_does_not_start("review41-closed-disk-older", true);
}

fn it_does_not_start(name: &str, is_older: bool) {
    let dir = TempDir::new(name);
    let path = dir.file("s.db");
    let path = path.to_str().unwrap();
    let made = Command::new(PROGRAM)
        .args(["create-account", path, "did:web:a.example.com"])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    // It has served before, and was ended as systemd ends it.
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
    if is_older {
        // A row that programs did not keep before, and that opening the store puts there.
        let conn = rusqlite::Connection::open(path).unwrap();
        let sql = "DELETE FROM sqlite_sequence WHERE name = 'event_kept'";
        assert_eq!(conn.execute(sql, []).unwrap(), 1);
        // Closed, it would take the two files beside the store with it.
        std::mem::forget(conn);
    }
    assert!(dir.file("s.db-wal").exists() && dir.file("s.db-shm").exists());

    let tried = where_nothing_can_be_written(&dir.0, &["power", path, "thrifty"]).output();
    if !tried.is_ok_and(|ran| ran.status.code() == Some(1)) {
        eprintln!("nothing was tried: only root can have a disk that is read-only");
        return;
    }
    if !is_older {
        let read = where_nothing_can_be_written(&dir.0, &["accounts", path]).output();
        assert!(read.unwrap().status.success(), "it can still be read");
    }
    let mut server = where_nothing_can_be_written(&dir.0, &["serve", path])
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
    let mut said = String::new();
    let (mut out, mut err) = (server.stdout.take().unwrap(), server.stderr.take().unwrap());
    out.read_to_string(&mut said).unwrap();
    err.read_to_string(&mut said).unwrap();
    assert_eq!(ended, Some(1), "it goes on, and can keep nothing: {said}");
    let why = "cannot be opened: Read-only file system (os error 30)\n";
    assert!(said.contains(path) && said.ends_with(why), "{said}");
}
