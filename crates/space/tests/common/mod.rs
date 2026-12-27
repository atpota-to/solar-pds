//! What the tests of this crate share: the files of vectors, and ways to put
//! things in another order and to damage what is read.
//!
//! The tests inside the crate use it too, through `lib.rs`.

// Each test file is a program of its own, and none uses all of this.
#![allow(dead_code, unused_imports)]
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

extern crate std;

use std::format;
use std::string::{String, ToString};
use std::vec::Vec;

pub use solarpds_testkit::{Rng, hex as unhex};

/// Reads a file from `tests/vectors/spaces`.
pub fn vectors(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/vectors/spaces")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// A piece of a vector file, as the server would have read it.
pub fn value(json: &serde_json::Value) -> solarpds_drisl::Value {
    solarpds_drisl::from_json(json.to_string().as_bytes()).unwrap()
}

/// `bytes` as hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Puts `these` in another order.
pub fn shuffle<T>(rng: &mut Rng, these: &mut [T]) {
    for at in (1..these.len()).rev() {
        these.swap(at, rng.index(at + 1));
    }
}

/// `bytes` with a few things done to it: cut short, a piece of it said twice
/// or left out, a byte changed, put in, or changed for another of them. Bytes
/// that go in are from `likely` half the time.
pub fn damage(rng: &mut Rng, bytes: &[u8], likely: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for _ in 0..=rng.index(3) {
        if out.is_empty() {
            break;
        }
        let at = rng.index(out.len());
        let end = (at + 1 + rng.index(24)).min(out.len());
        let new = if rng.chance(1, 2) {
            likely[rng.index(likely.len())]
        } else {
            rng.next_u64() as u8
        };
        match rng.below(7) {
            0 => out.truncate(at),
            1 => {
                let piece = out[at..end].to_vec();
                out.splice(at..at, piece);
            }
            2 => {
                out.drain(at..end);
            }
            3 => out[at] = new,
            4 => out.insert(at, new),
            5 => out[at] ^= 1 << rng.below(8),
            _ => {
                let other = rng.index(out.len());
                out.swap(at, other);
            }
        }
    }
    out
}
