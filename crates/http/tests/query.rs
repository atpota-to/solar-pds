//! Query strings.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_http::{QueryError, pairs, single};
use solarpds_testkit::Rng;

fn all(query: &str) -> Result<Vec<(String, String)>, QueryError> {
    pairs(query)
        .map(|pair| pair.map(|(n, v)| (n.into_owned(), v.into_owned())))
        .collect()
}

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_string(), value.to_string())
}

#[test]
fn pairs_are_split_and_decoded() {
    assert_eq!(all("").unwrap(), vec![]);
    assert_eq!(all("a=1").unwrap(), vec![pair("a", "1")]);
    assert_eq!(
        all("repo=did%3Aplc%3Aabc&collection=app.bsky.feed.post&rkey=3k~a_b-c.d").unwrap(),
        vec![
            pair("repo", "did:plc:abc"),
            pair("collection", "app.bsky.feed.post"),
            pair("rkey", "3k~a_b-c.d"),
        ]
    );
    // A plus is a space; an encoded plus is a plus.
    assert_eq!(all("q=a+b%2Bc%20d").unwrap(), vec![pair("q", "a b+c d")]);
    // Names are decoded too, hex digits in either case.
    assert_eq!(
        all("%6e%4E=%e2%9C%93").unwrap(),
        vec![pair("nN", "\u{2713}")]
    );
    // No equals sign, an empty value, an equals sign in the value.
    assert_eq!(
        all("flag&empty=&eq=a=b").unwrap(),
        vec![pair("flag", ""), pair("empty", ""), pair("eq", "a=b")]
    );
    // Empty pairs are passed over.
    assert_eq!(
        all("&&a=1&&b=2&").unwrap(),
        vec![pair("a", "1"), pair("b", "2")]
    );
    // The same name twice is two pairs, in order.
    assert_eq!(
        all("a=1&a=2").unwrap(),
        vec![pair("a", "1"), pair("a", "2")]
    );
}

#[test]
fn bad_encodings_are_refused() {
    for query in [
        "a=%",
        "a=%4",
        "a=%zz",
        "a=%4g",
        "%=1",
        "a=%ff",
        "a=%c3",
        "a=%c3%28",
        "a=%ed%a0%80",
    ] {
        assert_eq!(all(query), Err(QueryError::Encoding), "{query}");
        assert_eq!(single(query, "zzz"), Err(QueryError::Encoding), "{query}");
    }
    // A percent sign that was itself encoded is only a percent sign.
    assert_eq!(all("a=%25zz").unwrap(), vec![pair("a", "%zz")]);
}

#[test]
fn one_value_or_none() {
    let query = "did=did%3Aweb%3Aa.example&limit=5&limit=6";
    assert_eq!(
        single(query, "did").unwrap().as_deref(),
        Some("did:web:a.example")
    );
    assert_eq!(single(query, "cursor").unwrap(), None);
    assert_eq!(single(query, "limit"), Err(QueryError::Repeated));
    // The name is compared after decoding, and exactly.
    assert_eq!(single("%64id=x", "did").unwrap().as_deref(), Some("x"));
    assert_eq!(single("DID=x", "did").unwrap(), None);
    assert!(!QueryError::Repeated.to_string().is_empty());
}

/// Whatever text goes in comes back out, when encoded the way a client
/// would.
#[test]
fn decoding_undoes_encoding() {
    let mut rng = Rng::new(7);
    for _ in 0..5_000 {
        let text: String = (0..rng.index(12))
            .map(|_| match rng.below(4) {
                0 => char::from_u32(0x20 + rng.below(0x5f) as u32).unwrap(),
                1 => ['%', '+', '&', '=', '#', '?', ' ', '/'][rng.index(8)],
                2 => ['\u{e9}', '\u{2713}', '\u{1f33b}', '\0', '\n'][rng.index(5)],
                _ => (b'a' + rng.below(26) as u8) as char,
            })
            .collect();
        let mut encoded = String::new();
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() && rng.chance(9, 10) {
                encoded.push(byte as char);
            } else if byte == b' ' && rng.chance(1, 2) {
                encoded.push('+');
            } else {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
        let query = format!("a=1&{encoded}={encoded}&b=2");
        let found = all(&query).unwrap();
        // An empty name with an empty value is still a pair: `=`.
        assert_eq!(found[1], pair(&text, &text), "{query}");
    }
}
