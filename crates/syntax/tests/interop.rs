//! The official syntax vectors: every line of each `_valid` file must be
//! accepted and every line of each `_invalid` file refused.

#![allow(clippy::panic, clippy::unwrap_used)]

use solarpds_syntax::{AtIdentifier, Did, Handle, Nsid, RecordKey, Tid};
use std::path::PathBuf;

fn vectors(name: &str) -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/vectors/atproto-interop-tests")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    // Leading and trailing spaces are part of some test cases, so lines are
    // not trimmed. Blank lines and lines starting with '#' are comments.
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect();
    assert!(!lines.is_empty(), "{name} has no cases");
    lines
}

fn check(valid: &str, invalid: &str, ok: impl Fn(&str) -> bool) {
    for line in vectors(valid) {
        assert!(ok(&line), "{valid}: should accept {line:?}");
    }
    for line in vectors(invalid) {
        assert!(!ok(&line), "{invalid}: should refuse {line:?}");
    }
}

#[test]
fn did() {
    check(
        "syntax/did_syntax_valid.txt",
        "syntax/did_syntax_invalid.txt",
        |s| Did::new(s).is_ok(),
    );
}

#[test]
fn handle() {
    check(
        "syntax/handle_syntax_valid.txt",
        "syntax/handle_syntax_invalid.txt",
        |s| Handle::new(s).is_ok(),
    );
}

#[test]
fn nsid() {
    check(
        "syntax/nsid_syntax_valid.txt",
        "syntax/nsid_syntax_invalid.txt",
        |s| Nsid::new(s).is_ok(),
    );
}

#[test]
fn recordkey() {
    check(
        "syntax/recordkey_syntax_valid.txt",
        "syntax/recordkey_syntax_invalid.txt",
        |s| RecordKey::new(s).is_ok(),
    );
}

#[test]
fn tid() {
    check(
        "syntax/tid_syntax_valid.txt",
        "syntax/tid_syntax_invalid.txt",
        |s| Tid::parse(s).is_ok(),
    );
    for line in vectors("syntax/tid_syntax_valid.txt") {
        assert_eq!(Tid::parse(&line).unwrap().to_string(), line);
    }
}

#[test]
fn atidentifier() {
    check(
        "syntax/atidentifier_syntax_valid.txt",
        "syntax/atidentifier_syntax_invalid.txt",
        |s| AtIdentifier::new(s).is_ok(),
    );
}
