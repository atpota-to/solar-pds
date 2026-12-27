//! What no other test holds of `solarpds spaces`: this passes, and fails if
//! the one line it is about is changed.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;
#[path = "../../store/tests/space_support/mod.rs"]
mod space_support;
mod spaces_command;

use common::TempDir;
use solarpds_store::Store;
use space_support::{ALICE, FAR, START, account, put, record, space, uri};
use spaces_command::{program, text};
use std::process::Command;

/// What is in a space is not public, so it is written to a file that the
/// command has made itself, for its owner alone. In a folder that others can
/// write in, one of them could have put a file of theirs there, or a link to
/// one, under the name it goes by until it is whole. Then nothing is written.
#[test]
fn an_export_is_never_written_to_a_file_that_was_there() {
    let dir = TempDir::new("truth-export-planted");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let alice = account(&store, ALICE, true);
    let far = uri(FAR, "forum");
    let bytes = record("com.example.note", "private", &[]);
    store
        .space_write(
            &alice,
            space(&far),
            &[put("com.example.note/a", &bytes)],
            START,
        )
        .unwrap();
    drop(store);
    std::fs::write(dir.file("theirs"), b"").unwrap();
    // The shell's number is that of the command it becomes.
    let program = program();
    let output = Command::new("sh")
        .arg("-c")
        .arg("ln -s theirs \"out.car.partial-$$\" && exec \"$0\" \"$@\"")
        .arg(program.get_program())
        .args(program.get_args())
        .args(["spaces", "export", "s.db", ALICE, &far, "out.car"])
        .current_dir(&dir.0)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert_eq!(std::fs::read(dir.file("theirs")).unwrap(), b"");
    assert!(!dir.file("out.car").exists());
}
