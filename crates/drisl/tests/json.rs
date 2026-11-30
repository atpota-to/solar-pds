//! DRISL written out as JSON.
//!
//! The expected answers come from the official fixtures, and from a separate
//! JSON parser reading back what we wrote.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_drisl::{Cid, ErrorKind, Key, Value, to_json};
use solarpds_testkit::{Rng, b64, hex, json_to_value, read_json_vector};
use std::collections::BTreeMap;

fn json_of(drisl: &[u8]) -> String {
    let mut out = Vec::new();
    to_json(drisl, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

fn encode(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    assert!(v.encode(&mut out));
    out
}

/// The fixtures give the same value as bytes and as JSON. Ours, read back by
/// another parser, must be the same JSON value.
#[test]
fn data_model_fixtures() {
    let fixtures = read_json_vector("data-model/data-model-fixtures.json");
    for (i, f) in fixtures.as_array().unwrap().iter().enumerate() {
        let bytes = b64(f["cbor_base64"].as_str().unwrap());
        let ours: serde_json::Value = serde_json::from_str(&json_of(&bytes)).unwrap();
        assert_eq!(ours, f["json"], "fixture {i}");
    }
}

#[test]
fn exact_text() {
    // Small cases where the whole output is checked, byte for byte.
    assert_eq!(json_of(&hex("f6")), "null");
    assert_eq!(json_of(&hex("f5")), "true");
    assert_eq!(json_of(&hex("f4")), "false");
    assert_eq!(json_of(&hex("00")), "0");
    assert_eq!(json_of(&hex("1903e8")), "1000");
    assert_eq!(json_of(&hex("20")), "-1");
    assert_eq!(json_of(&hex("1b7fffffffffffffff")), "9223372036854775807");
    assert_eq!(json_of(&hex("3b7fffffffffffffff")), "-9223372036854775808");
    assert_eq!(json_of(&hex("60")), "\"\"");
    assert_eq!(json_of(&hex("80")), "[]");
    assert_eq!(json_of(&hex("a0")), "{}");
    assert_eq!(json_of(&hex("83010203")), "[1,2,3]");
    assert_eq!(json_of(&hex("8280a0")), "[[],{}]");
    // {"b": 1, "aa": [true, null]}: keys in stored order, shorter first.
    assert_eq!(
        json_of(&hex("a2616201626161 82f5f6".replace(' ', "").as_str())),
        "{\"b\":1,\"aa\":[true,null]}"
    );
    // Bytes of each length around a base64 group, without padding.
    assert_eq!(json_of(&hex("40")), "{\"$bytes\":\"\"}");
    assert_eq!(json_of(&hex("4166")), "{\"$bytes\":\"Zg\"}");
    assert_eq!(json_of(&hex("42666f")), "{\"$bytes\":\"Zm8\"}");
    assert_eq!(json_of(&hex("43666f6f")), "{\"$bytes\":\"Zm9v\"}");
    assert_eq!(json_of(&hex("44666f6f62")), "{\"$bytes\":\"Zm9vYg\"}");
    assert_eq!(json_of(&hex("43fbefff")), "{\"$bytes\":\"++//\"}");
    // A link is written as the CID's usual string.
    let cid = Cid::of_drisl(b"x");
    let link = encode(&Value::Link(cid.as_bytes().to_vec()));
    assert_eq!(json_of(&link), format!("{{\"$link\":\"{cid}\"}}"));
}

#[test]
fn strings_are_escaped_so_that_any_parser_reads_them_back() {
    let cases = [
        "plain",
        "quote \" and backslash \\",
        "line\nfeed, return\r, tab\t",
        "\u{0}\u{1}\u{8}\u{c}\u{1f}",
        "\u{7f} is not a control character to JSON",
        "é ☎ 😀 👨‍👩‍👧‍👧 \u{2028}\u{2029}",
        "</script> & <!-- -->",
        "\\u0041 is six characters, not one",
    ];
    for text in cases {
        let json = json_of(&encode(&Value::Text(text.into())));
        // No raw control character may appear in the output.
        assert!(json.bytes().all(|b| b >= 0x20), "{json:?}");
        let back: String = serde_json::from_str(&json).unwrap();
        assert_eq!(back, text);
        // The same goes for a map key.
        let mut map = BTreeMap::new();
        map.insert(Key::from(text), Value::Int(1));
        let json = json_of(&encode(&Value::Map(map)));
        let back: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(back[text], 1, "{json}");
    }
    assert_eq!(
        json_of(&encode(&Value::Text("a\u{1}b".into()))),
        "\"a\\u0001b\""
    );
}

#[test]
fn bad_input_is_refused_and_leaves_the_output_alone() {
    for (bytes, kind) in [
        (hex("fb3ff0000000000000"), ErrorKind::Float),
        (hex("a2616201616102"), ErrorKind::KeyOrder),
        (hex("8201"), ErrorKind::UnexpectedEnd),
        (hex("0000"), ErrorKind::TrailingBytes),
        (hex(""), ErrorKind::UnexpectedEnd),
        (hex("a10101"), ErrorKind::NonStringKey),
    ] {
        let mut out = b"kept".to_vec();
        assert_eq!(to_json(&bytes, &mut out).unwrap_err().kind, kind);
        assert_eq!(out, b"kept");
    }
    // The deepest nesting the decoder allows converts, and one more does not.
    let nested = |levels: usize| hex(&format!("{}00", "81".repeat(levels)));
    assert_eq!(
        json_of(&nested(32)),
        format!("{}0{}", "[".repeat(32), "]".repeat(32))
    );
    assert_eq!(
        to_json(&nested(33), &mut Vec::new()).unwrap_err().kind,
        ErrorKind::DepthExceeded
    );
}

fn random_text(rng: &mut Rng) -> String {
    const PIECES: &[&str] = &[
        "a", "b", "z", "$type", "é", "☎", "😀", "\u{0}", " ", "key", "/", "\"", "\\", "\n",
        "\u{1b}",
    ];
    (0..rng.index(6))
        .map(|_| PIECES[rng.index(PIECES.len())])
        .collect()
}

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    let top = if depth >= 5 { 6 } else { 8 };
    match rng.below(top) {
        0 => Value::Null,
        1 => Value::Bool(rng.chance(1, 2)),
        2 => Value::Int(if rng.chance(1, 2) {
            rng.next_u64() as i64
        } else {
            rng.below(2000) as i64 - 1000
        }),
        3 => Value::Text(random_text(rng)),
        4 => {
            let len = rng.index(40);
            Value::Bytes(rng.bytes(len))
        }
        5 => Value::Link(Cid::of_raw(&rng.bytes(4)).as_bytes().to_vec()),
        6 => Value::Array(
            (0..rng.index(5))
                .map(|_| random_value(rng, depth + 1))
                .collect(),
        ),
        _ => {
            let mut map = BTreeMap::new();
            for _ in 0..rng.index(5) {
                map.insert(Key(random_text(rng)), random_value(rng, depth + 1));
            }
            Value::Map(map)
        }
    }
}

/// Random values go out as JSON, are read by a separate parser, and come back
/// as the same value. The top level is always a map, as a record's is.
#[test]
fn random_values_survive_the_trip_through_json() {
    let mut rng = Rng::new(0x15_0a);
    for i in 0..20_000 {
        let mut map = BTreeMap::new();
        for _ in 0..rng.index(6) {
            map.insert(Key(random_text(&mut rng)), random_value(&mut rng, 1));
        }
        let value = Value::Map(map);
        let json = json_of(&encode(&value));
        let parsed: serde_json::Value =
            serde_json::from_str(&json).unwrap_or_else(|e| panic!("case {i}: {e}: {json}"));
        let back = json_to_value(&parsed).unwrap_or_else(|e| panic!("case {i}: {e}: {json}"));
        assert_eq!(back, value, "case {i}: {json}");
    }
}
