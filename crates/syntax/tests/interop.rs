//! The official syntax vectors: every line of each `_valid` file must be
//! accepted and every line of each `_invalid` file refused.

#![allow(clippy::panic, clippy::unwrap_used)]

use solarpds_syntax::{AtIdentifier, Did, Handle, Nsid, RecordKey, Tid};
use std::path::PathBuf;

fn vectors(name: &str) -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/vectors/atproto-interop-tests/syntax")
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

fn check(kind: &str, ok: impl Fn(&str) -> bool) {
    for line in vectors(&format!("{kind}_syntax_valid.txt")) {
        assert!(ok(&line), "{kind}: should accept {line:?}");
    }
    for line in vectors(&format!("{kind}_syntax_invalid.txt")) {
        assert!(!ok(&line), "{kind}: should refuse {line:?}");
    }
}

#[test]
fn did() {
    check("did", |s| Did::new(s).is_ok());
}

#[test]
fn handle() {
    check("handle", |s| Handle::new(s).is_ok());
}

#[test]
fn nsid() {
    check("nsid", |s| Nsid::new(s).is_ok());
}

#[test]
fn recordkey() {
    check("recordkey", |s| RecordKey::new(s).is_ok());
}

#[test]
fn tid() {
    check("tid", |s| Tid::parse(s).is_ok());
    for line in vectors("tid_syntax_valid.txt") {
        assert_eq!(Tid::parse(&line).unwrap().to_string(), line);
    }
}

#[test]
fn atidentifier() {
    check("atidentifier", |s| AtIdentifier::new(s).is_ok());
}
