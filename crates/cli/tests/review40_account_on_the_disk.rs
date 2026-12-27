//! Review of what a power cut can take from `create-account --handle`, at 08e9473. Whatever
//! goes out to the PLC directory is for good, so by then everything that was written of the
//! store has to be on the disk, a new store's file and its place in its folder included; and
//! by the time that a run says that the account is made, so has the account.
//!
//! What the program asks the kernel for is written down by `strace` and read here. Where
//! there is none, nothing is tried.
//!
//! This holds, and is kept for that.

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
use creating::Directory;
use std::collections::BTreeSet;
use std::process::Command;

/// The file that a call is about, as `strace -y` puts it: `fsync(4</folder/s.db-wal>)`.
fn file(call: &str) -> Option<&str> {
    let (_, rest) = call.split_once('<')?;
    Some(rest.split_once('>')?.0)
}

#[test]
fn everything_is_on_the_disk_before_anything_goes_out_and_before_it_is_said() {
    if Command::new("strace").arg("-V").output().is_err() {
        eprintln!("nothing was tried: there is no strace here");
        return;
    }
    let dir = TempDir::new("r40-disk");
    let folder = std::fs::canonicalize(dir.file(".")).unwrap();
    let folder = folder.to_str().unwrap();
    let directory = Directory::new();
    // A new store first, then one that is there.
    for handle in ["me.example.com", "you.example.com"] {
        let trace = dir.file(&format!("{handle}.trace"));
        let ran = Command::new("strace")
            .args(["-f", "-y", "-e"])
            .arg("trace=openat,write,pwrite64,ftruncate,fsync,fdatasync,connect,sendto")
            .arg("-o")
            .arg(&trace)
            .arg(env!("CARGO_BIN_EXE_solarpds"))
            .args(["create-account", "s.db", "--handle", handle])
            .args(["--hostname", "pds.example.com", "--plc", &directory.url])
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
        let trace = std::fs::read_to_string(trace).unwrap();
        // What was written or made and is not on the disk yet.
        let mut left: BTreeSet<String> = BTreeSet::new();
        let (mut went_out, mut said, mut written) = (0, 0, 0);
        for line in trace.lines() {
            let call = line.split_once(' ').map_or(line, |(_, call)| call).trim();
            let of_store =
                |file: &str| file.starts_with(&format!("{folder}/s.db")) && !file.ends_with("-shm");
            if call.starts_with("openat(") && call.contains("O_CREAT") {
                // The new file is after the `=`. It may have been there: that is as well.
                let made = call.rsplit_once(" = ").and_then(|(_, made)| file(made));
                if made.is_some_and(of_store) {
                    left.insert(folder.to_owned());
                }
            } else if call.starts_with("fsync(") || call.starts_with("fdatasync(") {
                left.remove(file(call).unwrap());
            } else if call.starts_with("connect(") && call.contains("AF_INET") {
                assert!(left.is_empty(), "{left:?} may be lost at {call}\n{trace}");
                went_out += 1;
            } else if call.starts_with("write(1<") && call.contains("created did:plc:") {
                assert!(left.is_empty(), "{left:?} may be lost at {call}\n{trace}");
                said += 1;
            } else if let Some(name) = file(call).filter(|name| of_store(name))
                && !call.starts_with("sendto")
            {
                left.insert(name.to_owned());
                written += 1;
            }
        }
        // Sent, and asked for.
        assert_eq!((went_out, said), (2, 1), "{trace}");
        assert!(written > 5, "{trace}");
    }
}
