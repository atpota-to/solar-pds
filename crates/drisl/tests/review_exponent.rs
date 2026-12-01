//! Review: the exponent of a number is clamped at 1,000,000, but the digits
//! of the number are not bounded, so a long enough number is read as the
//! wrong value instead of being refused or read exactly.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solarpds_drisl::{JsonErrorKind, Value, from_json};

/// 0.000…05 with a million digits after the point, times 10^1000001, is 50.
#[test]
fn a_long_fraction_with_a_large_exponent_is_read_exactly() {
    let json = format!("0.{}5e1000001", "0".repeat(999_999));
    // Check the arithmetic: the digits after the point are a million long.
    assert_eq!(json.len() - "0.".len() - "e1000001".len(), 1_000_000);
    let got = from_json(json.as_bytes());
    assert_eq!(
        got,
        Ok(Value::Int(50)),
        "the value is 5e-1000000 * 1e1000001 = 50"
    );
}

/// 1 followed by 1,000,001 zeros, times 10^-1000002, is 0.1: not a whole
/// number, so it must be refused.
#[test]
fn a_long_integer_with_a_large_negative_exponent_is_not_whole() {
    let json = format!("1{}e-1000002", "0".repeat(1_000_001));
    let got = from_json(json.as_bytes());
    assert_eq!(
        got.map_err(|e| e.kind),
        Err(JsonErrorKind::NotAnInteger),
        "the value is 1e1000001 * 1e-1000002 = 0.1"
    );
}

/// The same inside a record, as a client would send it: the field is read
/// as 10, a value nobody wrote.
#[test]
fn inside_an_object() {
    let json = format!("{{\"n\":1{}e-1000002}}", "0".repeat(1_000_001));
    let got = from_json(json.as_bytes()).map_err(|e| e.kind);
    assert_ne!(
        got.as_ref().ok().and_then(|v| v.get("n")),
        Some(&Value::Int(10)),
        "0.1 was read as 10"
    );
}
