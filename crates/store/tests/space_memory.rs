//! A repo in a space is taken in and written out in a few MiB, however large it
//! is, and on a stack no larger than a server gives a thread.
//!
//! This is the only test in its file, since it looks at the memory of the
//! whole program. That is read from /proc, so on Linux alone.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;
mod space_support;

use common::TempDir;
use solarpds_drisl::Cid;
use solarpds_space::{Commit, SetHash, star};
use solarpds_store::Store;
use solarpds_syntax::{Did, Tid};
use space_support::{ALICE, FAR, START, account, record, space, uri};
use std::collections::VecDeque;
use std::io::{self, Read};

/// How many records the repo has, and how long the text of each is.
const RECORDS: usize = 600;
const TEXT: usize = 100_000;

/// The records one after the other, each made when it is asked for.
fn made(i: usize) -> (String, Vec<u8>) {
    let text = format!("{i:06}").repeat(TEXT / 6);
    (
        format!("com.example.note/{i:06}"),
        record("com.example.note", &text, &[]),
    )
}

/// The archive of all of them, made as it is read.
struct Made {
    next: usize,
    ready: VecDeque<u8>,
}

impl Read for Made {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.ready.is_empty() && self.next <= RECORDS {
            let mut some = Vec::new();
            if self.next < RECORDS {
                let (at, bytes) = made(self.next);
                star::pair(at.as_bytes(), &bytes, &mut some);
            } else {
                star::end(&mut some);
            }
            self.next += 1;
            self.ready = some.into();
        }
        self.ready.read(out)
    }
}

/// A number of KiB from what the system says of this program.
fn status(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(name)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[test]
fn a_large_repo_is_never_in_memory() {
    let dir = TempDir::new("space-memory");
    let mut store = Store::open(&dir.file("s.db")).unwrap();
    let alice = account(&store, ALICE, true);
    let uri = uri(FAR, "room");
    let mut hash = SetHash::empty();
    for i in 0..RECORDS {
        let (at, bytes) = made(i);
        hash.add(&at, &Cid::of_drisl(&bytes)).unwrap();
    }
    let meta = Commit {
        repo: Did::new(ALICE).unwrap(),
        space: space(&uri),
        rev: Tid::from_parts(START, 0).unwrap(),
        data: hash.data(),
    }
    .star_meta();
    let mut first = Vec::new();
    star::head(&meta, &mut first);

    let before = status("VmRSS");
    let work = move || {
        let mut input = Made {
            next: 0,
            ready: first.into(),
        };
        let done = store
            .space_import_repo(&alice, space(&uri), &mut input, START)
            .unwrap();
        assert_eq!(done.data, hash.data());
        let taken_in = status("VmHWM");
        let head = store.space_head(&alice, space(&uri)).unwrap().unwrap();
        let written = store.space_archive(&head, &meta, &mut io::sink()).unwrap();
        assert!(written > (RECORDS * TEXT) as u64);
        let mut faults = 0;
        store.space_check(&mut |_, _| faults += 1).unwrap();
        assert_eq!(faults, 0);
        taken_in
    };
    let taken_in = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap();
    let after = status("VmHWM");
    println!("{before} KiB before, {taken_in} KiB with the import, {after} KiB with the archive");
    assert!(after - before < 8 * 1024, "{before} {taken_in} {after}");
}
