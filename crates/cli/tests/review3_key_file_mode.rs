//! Review of step 3: the store that holds the account's secret signing key
//! is readable by every user on the machine.
//!
//! `create-account` makes a new store with whatever mode the process's
//! umask gives, which under the usual 022 is 0644, and puts the 32 secret
//! bytes in it. Any other account on the box (the reverse proxy's user, a
//! compromised service) can read them and sign commits as the account.
//! `signing-key` puts a key into an existing store without looking at its
//! mode either.
//!
//! Changed from the reviewer's to run the program through
//! `SOLARPDS_TEST_RUNNER`, as the other command-line tests do, so that it
//! also runs under emulation for ARM.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn a_store_holding_a_signing_key_is_not_readable_by_others() {
    let dir = TempDir::new("review3-key-mode");
    // The usual umask, set explicitly so the test does not depend on the
    // environment it runs in.
    let made = Command::new("sh")
        .current_dir(&dir.0)
        .arg("-c")
        .arg(format!(
            "umask 022; exec {} '{}' create-account s.db did:plc:kkkkkkkkkkkkkkkkkkkkkkkk",
            std::env::var("SOLARPDS_TEST_RUNNER").unwrap_or_default(),
            env!("CARGO_BIN_EXE_solarpds")
        ))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let mut open_to_others = Vec::new();
    for name in ["s.db", "s.db-wal", "s.db-shm"] {
        if let Ok(meta) = std::fs::metadata(dir.file(name)) {
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                open_to_others.push(format!("{name} {mode:o}"));
            }
        }
    }
    assert!(
        open_to_others.is_empty(),
        "the account's secret key is in files others may read: {open_to_others:?}"
    );
}
