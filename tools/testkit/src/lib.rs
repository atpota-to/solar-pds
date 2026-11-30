//! Shared helpers for tests. Never part of a shipped build.

use solarpds_drisl::{Cid, Key, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The vendored copy of the official atproto interop test files.
pub fn vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors/atproto-interop-tests")
}

/// Reads one vector file, given its path inside the interop test files.
pub fn read_vector(rel: &str) -> String {
    let path = vectors_dir().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Reads and parses a JSON vector file.
pub fn read_json_vector(rel: &str) -> serde_json::Value {
    serde_json::from_str(&read_vector(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// Decodes standard base64. Padding is optional, as atproto allows.
pub fn b64(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes().filter(|c| *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("not base64: {s:?}"),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// Decodes hexadecimal.
pub fn hex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2), "odd-length hex: {s:?}");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or_else(|_| panic!("not hex: {s:?}")))
        .collect()
}

/// A small seeded random source (SplitMix64). The same seed always gives the
/// same sequence, so a failing test can be replayed from the seed it prints.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `0..n`. `n` must not be zero.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// An index into something of length `len`, which must not be zero.
    pub fn index(&mut self, len: usize) -> usize {
        self.below(len as u64) as usize
    }

    /// True with probability `num` in `den`.
    pub fn chance(&mut self, num: u64, den: u64) -> bool {
        self.below(den) < num
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_u64() as u8).collect()
    }
}

/// Converts JSON to the atproto data model, following the atproto JSON
/// conventions: `{"$link": ...}` is a link, `{"$bytes": ...}` is a byte
/// string, and numbers must be integers.
///
/// This is test support, not the server's JSON layer. It exists so fixtures
/// written as JSON can be compared with their binary form.
pub fn json_to_value(json: &serde_json::Value) -> Result<Value, String> {
    use serde_json::Value as J;
    Ok(match json {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => Value::Int(n.as_i64().ok_or_else(|| format!("not an integer: {n}"))?),
        J::String(s) => Value::Text(s.clone()),
        J::Array(items) => Value::Array(items.iter().map(json_to_value).collect::<Result<_, _>>()?),
        J::Object(map) => {
            if let Some(link) = map.get("$link") {
                let (1, Some(s)) = (map.len(), link.as_str()) else {
                    return Err("malformed $link".into());
                };
                let cid = Cid::parse(s).map_err(|e| format!("$link: {e}"))?;
                return Ok(Value::Link(cid.as_bytes().to_vec()));
            }
            if let Some(bytes) = map.get("$bytes") {
                let (1, Some(s)) = (map.len(), bytes.as_str()) else {
                    return Err("malformed $bytes".into());
                };
                return Ok(Value::Bytes(b64(s)));
            }
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(Key(k.clone()), json_to_value(v)?);
            }
            Value::Map(out)
        }
    })
}
