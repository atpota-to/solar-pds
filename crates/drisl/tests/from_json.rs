//! Reading JSON into the data model: what is accepted, what is refused, and
//! that what comes back is what `to_json` wrote.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::Map;
use solarpds_drisl::{
    Cid, JsonErrorKind, Key, MAX_DEPTH, Value, from_json, from_plain_json, to_json, validate,
};
use solarpds_testkit::{Rng, json_to_value};

fn ok(json: &str) -> Value {
    from_json(json.as_bytes()).unwrap_or_else(|e| panic!("{json:?}: {e}"))
}

fn refused(json: &str) -> JsonErrorKind {
    match from_json(json.as_bytes()) {
        Ok(v) => panic!("{json:?} was accepted as {v:?}"),
        Err(e) => e.kind,
    }
}

#[test]
fn numbers() {
    for (json, want) in [
        ("0", 0),
        ("-0", 0),
        ("-0.0", 0),
        ("123", 123),
        ("123.0", 123),
        ("123.000e0", 123),
        ("1e2", 100),
        ("1E+2", 100),
        ("1.5e1", 15),
        ("100e-2", 1),
        ("0.0001e4", 1),
        ("0e999999999999999999999", 0),
        ("9223372036854775807", i64::MAX),
        ("-9223372036854775808", i64::MIN),
        ("922337203685477580.7e1", i64::MAX),
        ("-1", -1),
    ] {
        assert_eq!(ok(json), Value::Int(want), "{json}");
    }
    for json in [
        "1.5",
        "0.1",
        "1e-1",
        "123.456",
        "9223372036854775808",
        "-9223372036854775809",
        "1e19",
        "1e99999999999999999999",
        "1e-99999999999999999999",
        "99999999999999999999",
    ] {
        assert_eq!(refused(json), JsonErrorKind::NotAnInteger, "{json}");
    }
    for json in [
        "01", "-01", "1.", ".5", "1e", "1e+", "+1", "-", "--1", "0x10", "1_000",
    ] {
        let kind = refused(json);
        assert!(
            matches!(kind, JsonErrorKind::Syntax | JsonErrorKind::TrailingData),
            "{json}: {kind:?}"
        );
    }
}

#[test]
fn strings() {
    for (json, want) in [
        (r#""""#, ""),
        (r#""plain""#, "plain"),
        (r#""\"\\\/\b\f\n\r\t""#, "\"\\/\u{8}\u{c}\n\r\t"),
        (r#""\u0041\u00e9\u4e2d""#, "Aé中"),
        (r#""\ud83d\ude00""#, "😀"),
        (r#""\uD83D\uDE00""#, "😀"),
        (r#""\u0000""#, "\0"),
        ("\"é中😀\"", "é中😀"),
    ] {
        assert_eq!(ok(json), Value::Text(want.into()), "{json}");
    }
    for (json, kind) in [
        (r#""\ud83d""#, JsonErrorKind::LoneSurrogate),
        (r#""\ude00""#, JsonErrorKind::LoneSurrogate),
        (r#""\ud83d\u0041""#, JsonErrorKind::LoneSurrogate),
        (r#""\ud83dx""#, JsonErrorKind::LoneSurrogate),
        (r#""\x""#, JsonErrorKind::Syntax),
        (r#""\u12""#, JsonErrorKind::Syntax),
        (r#""\u12g4""#, JsonErrorKind::Syntax),
        ("\"a\nb\"", JsonErrorKind::Syntax),
        ("\"tab\there\"", JsonErrorKind::Syntax),
        ("\"open", JsonErrorKind::Syntax),
        ("'single'", JsonErrorKind::Syntax),
    ] {
        assert_eq!(refused(json), kind, "{json:?}");
    }
    assert_eq!(
        from_json(b"\"\xff\"").unwrap_err().kind,
        JsonErrorKind::Utf8
    );
    assert_eq!(from_json(b"[\"ok\", \"\xc3\"]").unwrap_err().at, 8);
}

#[test]
fn structure() {
    assert_eq!(ok(" [ ] "), Value::Array(vec![]));
    assert_eq!(ok("{}"), Value::Map(Map::new()));
    assert_eq!(
        ok(r#"{"b":[true,false,null],"a":{"c":1}}"#),
        json_to_value(&serde_json::json!({"b": [true, false, null], "a": {"c": 1}})).unwrap()
    );
    for json in [
        "",
        " ",
        "[",
        "]",
        "[1,]",
        "[,1]",
        "[1 2]",
        "{",
        r#"{"a"}"#,
        r#"{"a":}"#,
        r#"{"a":1,}"#,
        r#"{a:1}"#,
        r#"{"a":1 "b":2}"#,
        "tru",
        "nul",
        "True",
        "NaN",
        "Infinity",
        "/* */ 1",
        "[1] // x",
    ] {
        let kind = refused(json);
        assert!(
            matches!(kind, JsonErrorKind::Syntax | JsonErrorKind::TrailingData),
            "{json:?}: {kind:?}"
        );
    }
    assert_eq!(refused("1 2"), JsonErrorKind::TrailingData);
    assert_eq!(refused(r#"{"a":1,"a":2}"#), JsonErrorKind::DuplicateKey);
    assert_eq!(refused(r#"{"a":1,"a":2}"#), JsonErrorKind::DuplicateKey);
}

/// The nesting limit is the decoder's own, so anything read here can be
/// encoded and read back by the strict decoder.
#[test]
fn nesting_stops_where_the_decoder_does() {
    for depth in [MAX_DEPTH - 1, MAX_DEPTH] {
        for (open, close) in [("[", "]"), ("{\"a\":", "}")] {
            let json = format!("{}1{}", open.repeat(depth), close.repeat(depth));
            let value = ok(&json);
            let mut bytes = Vec::new();
            assert!(value.encode(&mut bytes));
            validate(&bytes).unwrap_or_else(|e| panic!("depth {depth}: {e}"));
        }
    }
    let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
    assert_eq!(refused(&deep), JsonErrorKind::TooDeep);
    // Far deeper than the stack would allow, if the limit were not checked
    // first.
    let very = "[".repeat(1_000_000);
    assert_eq!(refused(&very), JsonErrorKind::TooDeep);
}

#[test]
fn links_and_bytes() {
    let cid = "bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity";
    let link = Cid::parse(cid).unwrap();
    assert_eq!(
        ok(&format!(r#"{{"$link":"{cid}"}}"#)),
        Value::Link(link.as_bytes().to_vec())
    );
    for (json, bytes) in [
        (r#"{"$bytes":""}"#, &b""[..]),
        (r#"{"$bytes":"AQID"}"#, &[1, 2, 3][..]),
        (r#"{"$bytes":"AQI"}"#, &[1, 2][..]),
        (r#"{"$bytes":"AQI="}"#, &[1, 2][..]),
        (r#"{"$bytes":"AQ=="}"#, &[1][..]),
        (r#"{"$bytes":"AQ"}"#, &[1][..]),
        (r#"{"$bytes":"+/+/"}"#, &[0xfb, 0xff, 0xbf][..]),
    ] {
        assert_eq!(ok(json), Value::Bytes(bytes.to_vec()), "{json}");
    }
    for json in [
        r#"{"$link":1234}"#.to_owned(),
        r#"{"$link":"."}"#.to_owned(),
        r#"{"$link":null}"#.to_owned(),
        format!(r#"{{"$link":"{cid}","other":"blah"}}"#),
        format!(r#"{{"$link":"{cid}","$bytes":"AQID"}}"#),
        // A CID in another base is not one atproto writes.
        "{\"$link\":\"QmQg1v4o9xdT3Q14wh4S7dxZkDjyZ9ssFzFzyep1YrVJBY\"}".to_owned(),
    ] {
        assert_eq!(refused(&json), JsonErrorKind::BadLink, "{json}");
    }
    for json in [
        r#"{"$bytes":[1,2,3]}"#,
        r#"{"$bytes":"AQID","other":"blah"}"#,
        r#"{"$bytes":"A"}"#,
        r#"{"$bytes":"AQ==="}"#,
        r#"{"$bytes":"A=Q="}"#,
        r#"{"$bytes":"AR"}"#,
        r#"{"$bytes":"AQ-_"}"#,
        r#"{"$bytes":"AQ ID"}"#,
    ] {
        assert_eq!(refused(json), JsonErrorKind::BadBytes, "{json}");
    }
    // A key that only looks like one of them is an ordinary key.
    assert!(matches!(ok(r#"{"$linked":"x"}"#), Value::Map(_)));
}

/// What is plain JSON and not atproto's has no links and no bytes, and what is no text in
/// UTF-8 is read as what stands for it there.
#[test]
fn plain_json_has_only_what_json_has() {
    let plain = |json: &str| from_plain_json(json.as_bytes()).unwrap();
    for json in [r#"{"$link":"did:key:z"}"#, r#"{"$bytes":"AQID"}"#] {
        assert!(matches!(plain(json), Value::Map(_)), "{json}");
    }
    for (json, text) in [
        (r#""\ud83d""#, "\u{fffd}"),
        (r#""\ude00x""#, "\u{fffd}x"),
        (r#""\ud83dx""#, "\u{fffd}x"),
        (r#""\ud83d\u0041""#, "\u{fffd}A"),
        (r#""\ud83d\ud83d\ude00""#, "\u{fffd}\u{1f600}"),
        (r#""\ud83d\ude00""#, "\u{1f600}"),
    ] {
        assert_eq!(plain(json), Value::Text(text.into()), "{json}");
    }
    // In all else it is as strict.
    for json in [r#"{"a":1,"a":2}"#, r#""\ud83d\u00g0""#, "1.5", "{} {}"] {
        assert!(from_plain_json(json.as_bytes()).is_err(), "{json}");
    }
}

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    let pick = if depth >= 6 {
        rng.below(6)
    } else {
        rng.below(8)
    };
    match pick {
        0 => Value::Null,
        1 => Value::Bool(rng.chance(1, 2)),
        2 => Value::Int(match rng.below(4) {
            0 => rng.next_u64() as i64,
            1 => i64::MIN + rng.below(3) as i64,
            2 => i64::MAX - rng.below(3) as i64,
            _ => rng.below(2000) as i64 - 1000,
        }),
        3 => Value::Text(random_text(rng)),
        4 => Value::Bytes((0..rng.below(40)).map(|_| rng.next_u64() as u8).collect()),
        5 => {
            let data: Vec<u8> = (0..8).map(|_| rng.next_u64() as u8).collect();
            let cid = if rng.chance(1, 2) {
                Cid::of_drisl(&data)
            } else {
                Cid::of_raw(&data)
            };
            Value::Link(cid.as_bytes().to_vec())
        }
        6 => Value::Array(
            (0..rng.below(5))
                .map(|_| random_value(rng, depth + 1))
                .collect(),
        ),
        _ => Value::Map(
            (0..rng.below(5))
                .map(|_| (Key(random_text(rng)), random_value(rng, depth + 1)))
                .collect(),
        ),
    }
}

fn random_text(rng: &mut Rng) -> String {
    const PIECES: &[&str] = &[
        "a", "b", "$type", "$link", "$bytes", "\"", "\\", "/", "\n", "\u{0}", "\u{1f}", "\u{7f}",
        "é", "中", "😀", "\u{2028}", " ", "{}", "[]",
    ];
    (0..rng.below(6))
        .map(|_| PIECES[rng.index(PIECES.len())])
        .collect()
}

/// Whatever `to_json` writes, `from_json` reads back as the same value and
/// the same bytes, apart from maps that happen to look like a link or a byte
/// string, which `to_json` cannot tell from one.
#[test]
fn what_to_json_writes_comes_back() {
    let mut rng = Rng::new(0x6a73_6f6e);
    let mut checked = 0;
    for _ in 0..20_000 {
        let value = random_value(&mut rng, 0);
        let mut bytes = Vec::new();
        assert!(value.encode(&mut bytes));
        let mut json = Vec::new();
        to_json(&bytes, &mut json).unwrap();
        let looks_special = |v: &Value| -> bool {
            fn walk(v: &Value) -> bool {
                match v {
                    Value::Map(m) => {
                        m.keys().any(|k| k.0 == "$link" || k.0 == "$bytes") || m.values().any(walk)
                    }
                    Value::Array(a) => a.iter().any(walk),
                    _ => false,
                }
            }
            walk(v)
        };
        match from_json(&json) {
            Ok(back) => {
                assert_eq!(back, value, "{}", String::from_utf8_lossy(&json));
                checked += 1;
            }
            Err(e) => assert!(
                looks_special(&value),
                "{e}: {}",
                String::from_utf8_lossy(&json)
            ),
        }
    }
    assert!(checked > 15_000, "{checked}");
}

/// Damaged JSON never panics. Whatever is accepted encodes to canonical
/// DRISL, and agrees with serde_json, a widely used strict parser, wherever
/// the two can be compared: serde_json keeps the last of two equal keys,
/// where this refuses them.
#[test]
fn damaged_json() {
    let seeds = [
        r#"{"$type":"app.bsky.feed.post","text":"hi \u00e9 \ud83d\ude00 é","createdAt":"2024-01-01T00:00:00Z","n":[1,-2,30,40],"x":{"$link":"bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity"},"b":{"$bytes":"AQID"},"t":true,"f":false,"z":null}"#,
        r#"[[[{"a":[]}]],{"":""},"\"\\\/\b\f\n\r\t",0,-0,100000,1]"#,
        // Numbers in the forms serde_json reads as floats: checked for
        // panics and canonical output, not compared.
        r#"[1.0,1e5,-0.0,1.5e1,100e-2,0.5,1e400]"#,
    ];
    let mut rng = Rng::new(0x6461_6d61);
    let (mut accepted, mut compared) = (0, 0);
    for round in 0..60_000 {
        let mut input = seeds[round % seeds.len()].as_bytes().to_vec();
        for _ in 0..1 + rng.below(4) {
            let at = rng.index(input.len() + 1);
            match rng.below(4) {
                0 if at < input.len() => {
                    input.remove(at);
                }
                1 => input.insert(
                    at,
                    b"{}[]\":,0123456789.eE+-\\u tfnal\x00\x80\xff"[rng.index(32)],
                ),
                2 if at < input.len() => input[at] = rng.next_u64() as u8,
                _ => {
                    let from = rng.index(input.len());
                    let piece = input[from..(from + 4).min(input.len())].to_vec();
                    input.splice(at..at, piece);
                }
            }
        }
        let ours = from_json(&input);
        if let Ok(value) = &ours {
            accepted += 1;
            let mut bytes = Vec::new();
            assert!(value.encode(&mut bytes));
            validate(&bytes).unwrap();
        }
        let theirs: Result<serde_json::Value, _> = serde_json::from_slice(&input);
        let duplicate = matches!(&ours, Err(e) if e.kind == JsonErrorKind::DuplicateKey);
        match (&ours, theirs) {
            (Ok(value), Ok(json)) => {
                // serde_json reads `1.0` and `1e5` as floats, which the
                // test's own conversion does not take, so those cannot be
                // compared.
                if let Ok(theirs) = json_to_value(&json) {
                    compared += 1;
                    assert_eq!(value, &theirs, "{}", String::from_utf8_lossy(&input));
                }
            }
            (Ok(_), Err(e)) => panic!(
                "accepted what serde_json refuses ({e}): {}",
                String::from_utf8_lossy(&input)
            ),
            (Err(e), Ok(json)) => {
                // Refusing what serde_json reads is right only for the data
                // model's own rules.
                let fair = duplicate
                    || matches!(
                        e.kind,
                        JsonErrorKind::NotAnInteger
                            | JsonErrorKind::BadLink
                            | JsonErrorKind::BadBytes
                    );
                assert!(
                    fair,
                    "{e} where serde_json read {json}: {}",
                    String::from_utf8_lossy(&input)
                );
            }
            (Err(_), Err(_)) => {}
        }
    }
    assert!(
        accepted > 1_000 && compared > 1_000,
        "{accepted} {compared}"
    );
}
