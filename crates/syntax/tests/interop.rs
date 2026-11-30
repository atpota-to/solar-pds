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

#[test]
fn views_hand_back_the_string_they_checked() {
    use solarpds_syntax::RepoPath;
    assert_eq!(Did::new("did:plc:abc").unwrap().as_str(), "did:plc:abc");
    assert_eq!(Handle::new("a.example").unwrap().as_str(), "a.example");
    assert_eq!(Nsid::new("a.b.c").unwrap().as_str(), "a.b.c");
    assert_eq!(RecordKey::new("self").unwrap().as_str(), "self");
    assert_eq!(
        AtIdentifier::new("did:plc:abc").unwrap().as_str(),
        "did:plc:abc"
    );
    assert_eq!(
        AtIdentifier::new("a.example").unwrap().as_str(),
        "a.example"
    );
    assert!(matches!(
        AtIdentifier::new("did:plc:abc").unwrap(),
        AtIdentifier::Did(_)
    ));
    assert!(matches!(
        AtIdentifier::new("a.example").unwrap(),
        AtIdentifier::Handle(_)
    ));
    assert_eq!(RepoPath::new("a.b.c/self").unwrap().as_str(), "a.b.c/self");
    // And print as themselves.
    assert_eq!(Did::new("did:plc:abc").unwrap().to_string(), "did:plc:abc");
    assert_eq!(
        RepoPath::new("a.b.c/self").unwrap().to_string(),
        "a.b.c/self"
    );
}

#[test]
fn errors_say_which_rule_was_broken() {
    use solarpds_syntax::SyntaxError::{Empty, InvalidCharacter, InvalidStructure, TooLong};
    assert_eq!(Tid::parse(""), Err(Empty));
    assert_eq!(Tid::parse("3jzfcijpj2z2"), Err(InvalidStructure));
    assert_eq!(Tid::parse("3jzfcijpj2z2aa"), Err(TooLong));
    assert_eq!(Tid::parse("3jzfcijpj2z21"), Err(InvalidCharacter));
    assert_eq!(Tid::parse("kjzfcijpj2z2a"), Err(InvalidStructure));
    assert_eq!(Handle::new(""), Err(Empty));
    assert_eq!(Handle::new("a..b"), Err(Empty));
    assert_eq!(Handle::new("a_b.example"), Err(InvalidCharacter));
    assert_eq!(Handle::new("-a.example"), Err(InvalidStructure));
    assert_eq!(Handle::new("localhost"), Err(InvalidStructure));
    assert_eq!(
        Handle::new(&format!("{}.example", "a".repeat(64))),
        Err(TooLong)
    );
    assert_eq!(Did::new("plc:abc"), Err(InvalidStructure));
    assert_eq!(Did::new("did:PLC:abc"), Err(InvalidCharacter));
    assert_eq!(
        Did::new(&format!("did:plc:{}", "a".repeat(2048))),
        Err(TooLong)
    );
    assert_eq!(Nsid::new("a.b"), Err(InvalidStructure));
    assert_eq!(Nsid::new("a.b.3c"), Err(InvalidStructure));
    assert_eq!(RecordKey::new(&"a".repeat(513)), Err(TooLong));
    let messages = [Empty, TooLong, InvalidCharacter, InvalidStructure].map(|e| e.to_string());
    for m in &messages {
        assert!(m.len() > 10, "{m:?}");
        assert_eq!(messages.iter().filter(|o| *o == m).count(), 1);
    }
}

#[test]
fn tid_bits_are_where_the_spec_puts_them() {
    // Timestamp 1 and clock identifier 1: the timestamp sits ten bits up.
    let t = Tid::from_parts(1, 1).unwrap();
    assert_eq!(t.as_u64(), (1 << 10) | 1);
    assert_eq!(t.to_string(), "2222222222323");
    // Every character carries five bits, the last one the lowest.
    assert_eq!(Tid::parse("2222222222223").unwrap().as_u64(), 1);
    assert_eq!(Tid::parse("2222222222232").unwrap().as_u64(), 32);
    assert_eq!(Tid::parse("3222222222222").unwrap().as_u64(), 1 << 60);
    assert_eq!(Tid::parse("2222222222233").unwrap().as_u64(), 33);
}
