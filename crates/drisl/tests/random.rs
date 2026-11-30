//! Randomised checks. Each test is seeded, so a failure can be replayed.
//!
//! The property that matters most for a format used for hashing: if the
//! decoder accepts some bytes, encoding what it decoded must give back exactly
//! those bytes. Otherwise two different byte strings would stand for the same
//! data, and a hash would stop being a name for it.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_drisl::{Cid, Key, Value, validate};
use solarpds_testkit::{Rng, b64, read_json_vector};
use std::collections::BTreeMap;

fn random_text(rng: &mut Rng) -> String {
    const PIECES: &[&str] = &[
        "a", "b", "z", "$type", "é", "☎", "😀", "\u{0}", " ", "key", "/", "\"",
    ];
    (0..rng.index(6))
        .map(|_| PIECES[rng.index(PIECES.len())])
        .collect()
}

fn random_int(rng: &mut Rng) -> i64 {
    // Lean on the values where the encoding changes width.
    const EDGES: &[i64] = &[
        0,
        1,
        23,
        24,
        255,
        256,
        65_535,
        65_536,
        4_294_967_295,
        4_294_967_296,
        i64::MAX,
        -1,
        -24,
        -25,
        -256,
        -257,
        -65_536,
        -65_537,
        -4_294_967_296,
        -4_294_967_297,
        i64::MIN,
    ];
    if rng.chance(2, 3) {
        EDGES[rng.index(EDGES.len())]
    } else {
        rng.next_u64() as i64
    }
}

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    let top = if depth >= 5 { 6 } else { 8 };
    match rng.below(top) {
        0 => Value::Null,
        1 => Value::Bool(rng.chance(1, 2)),
        2 => Value::Int(random_int(rng)),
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

fn encode(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    assert!(v.encode(&mut out));
    out
}

#[test]
fn random_values_round_trip() {
    let mut rng = Rng::new(0x5eed_0001);
    for i in 0..20_000 {
        let value = random_value(&mut rng, 0);
        let bytes = encode(&value);
        validate(&bytes).unwrap_or_else(|e| panic!("case {i}: {e}: {value:?}"));
        assert_eq!(Value::decode(&bytes).unwrap(), value, "case {i}");
    }
}

fn mutate(rng: &mut Rng, input: &[u8]) -> Vec<u8> {
    let mut out = input.to_vec();
    for _ in 0..1 + rng.index(3) {
        if out.is_empty() {
            out.push(rng.next_u64() as u8);
            continue;
        }
        let at = rng.index(out.len());
        match rng.below(7) {
            0 => out[at] ^= 1 << rng.below(8),
            1 => out[at] = rng.next_u64() as u8,
            2 => out.insert(at, rng.next_u64() as u8),
            3 => {
                out.remove(at);
            }
            4 => out.truncate(at),
            5 => {
                // Repeat a slice, which makes duplicate keys and misplaced items.
                let end = (at + 1 + rng.index(8)).min(out.len());
                let piece = out[at..end].to_vec();
                let to = rng.index(out.len() + 1);
                out.splice(to..to, piece);
            }
            _ => {
                // Swap two slices, which puts keys out of order.
                let other = rng.index(out.len());
                out.swap(at, other);
            }
        }
    }
    out
}

#[test]
fn whatever_is_accepted_is_canonical() {
    let mut rng = Rng::new(0x5eed_0002);
    let mut corpus: Vec<Vec<u8>> = read_json_vector("data-model/data-model-fixtures.json")
        .as_array()
        .unwrap()
        .iter()
        .map(|f| b64(f["cbor_base64"].as_str().unwrap()))
        .collect();
    for _ in 0..200 {
        corpus.push(encode(&random_value(&mut rng, 0)));
    }

    let (mut accepted, mut refused) = (0u32, 0u32);
    for i in 0..300_000 {
        let base = &corpus[rng.index(corpus.len())];
        let bytes = mutate(&mut rng, base);
        // Neither path may panic, and they must agree.
        let checked = validate(&bytes);
        let decoded = Value::decode(&bytes);
        assert_eq!(checked.is_ok(), decoded.is_ok(), "case {i}: {bytes:02x?}");
        match decoded {
            Ok(value) => {
                accepted += 1;
                assert_eq!(
                    encode(&value),
                    bytes,
                    "case {i}: accepted bytes are not canonical"
                );
            }
            Err(e) => {
                refused += 1;
                assert_eq!(checked.unwrap_err(), e, "case {i}");
                assert!(
                    e.offset <= bytes.len(),
                    "case {i}: error offset past the input"
                );
            }
        }
    }
    // The test means little unless both outcomes happen often.
    assert!(accepted > 10_000, "only {accepted} mutants accepted");
    assert!(refused > 10_000, "only {refused} mutants refused");
}

#[test]
fn random_bytes_never_panic() {
    let mut rng = Rng::new(0x5eed_0003);
    for _ in 0..200_000 {
        let len = rng.index(24);
        let bytes = rng.bytes(len);
        if let Ok(value) = Value::decode(&bytes) {
            assert_eq!(encode(&value), bytes);
        }
    }
}
