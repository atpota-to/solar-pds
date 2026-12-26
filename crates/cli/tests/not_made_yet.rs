//! What the program has a name for and nothing behind it. Whoever makes one of them takes it
//! out here, and out of the release's way.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::Path;
use std::process::Command;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

/// The ways to come to something that is not made yet, with as little as gets there.
const NAMED: [&[&str]; 14] = [
    &["plc", "key", "a.key"],
    &["plc", "look", "s.db"],
    &["plc", "change", "s.db"],
    &["recover", "s.db", DID, "--hostname", "here.test"],
    &["delete-account", "s.db", DID],
    &["activate", "s.db", DID, "--plc", "http://127.0.0.1:1"],
    &["move-in", "s.db", "--allow-http"],
    &["move-out", "s.db", DID, "--close"],
    &["move-out", "s.db", DID, "--forget"],
    &["move-out", "s.db", DID, "--leave-missing-blobs"],
    &["move-out", "s.db", DID, "--address-in-did"],
    &["move-out", "s.db", DID, "--allow-http"],
    &[
        "let-in",
        "s.db",
        "did:web:me.test",
        "--hostname",
        "here.test",
    ],
    &[
        "let-out",
        "s.db",
        "did:web:me.test",
        "--to",
        "http://127.0.0.1:1",
    ],
];

#[test]
fn what_is_not_made_yet_says_so_and_does_nothing() {
    let dir = std::env::temp_dir().join(format!("solarpds-not-made-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    drop(solarpds_store::Store::open(&dir.join("s.db")).unwrap());
    for args in NAMED {
        let mut run = Command::new(env!("CARGO_BIN_EXE_solarpds"));
        let ran = run.current_dir(&dir).args(args).output().unwrap();
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(
            !ran.status.success() && said.contains("is not made yet"),
            "{args:?}: {said}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Where the sources of the program say that something is not made.
fn left(dir: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            left(&path, found);
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            if line.contains("not_made(") && !line.starts_with("fn not_made(") {
                found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
            }
        }
    }
}

#[test]
#[ignore = "the commands of a migration have their names first and are made one after the other: \
            this has to pass before a release"]
fn nothing_is_released_that_is_not_made() {
    let mut found = Vec::new();
    left(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(found.is_empty(), "not made yet:\n{}", found.join("\n"));
}
