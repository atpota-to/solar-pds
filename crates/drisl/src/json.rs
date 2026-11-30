//! Writing DRISL out as JSON, the way atproto's HTTP API presents records.
//!
//! The mapping is atproto's own, not DAG-JSON: a link becomes
//! `{"$link": "<cid>"}` and a byte string becomes `{"$bytes": "<base64>"}`.
//! Everything else maps to the JSON type of the same name.
//!
//! This goes straight from the encoded bytes to JSON text. Nothing is built
//! in between, so the only memory used is the output.

use crate::decode::{Decoder, Error, Item, MAX_DEPTH};
use alloc::vec::Vec;

/// What is still to be written of an array or map that has been opened.
#[derive(Clone, Copy)]
struct Open {
    /// Items left: elements of an array, or keys and values of a map.
    remaining: usize,
    is_map: bool,
    /// Whether anything has been written inside it yet.
    started: bool,
}

const CLOSED: Open = Open {
    remaining: 0,
    is_map: false,
    started: false,
};

/// Appends the JSON form of one DRISL object to `out`.
///
/// The input is checked as it is read, with the same strictness as
/// [`crate::validate`]. On an error `out` is left as it was.
///
/// Map keys come out in the order they are stored, which is the canonical
/// one: shorter keys first. Integers are written in full, including those too
/// large for a JavaScript number to hold exactly.
pub fn to_json(drisl: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
    let start = out.len();
    let result = write(drisl, out);
    if result.is_err() {
        out.truncate(start);
    }
    result
}

fn write(drisl: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
    let mut d = Decoder::new(drisl);
    let mut stack = [CLOSED; MAX_DEPTH];
    let mut depth = 0usize;
    loop {
        // Punctuation that goes before the next item.
        let mut is_key = false;
        if let Some(open) = depth.checked_sub(1).and_then(|i| stack.get_mut(i)) {
            let is_value = open.is_map && open.remaining % 2 == 1;
            is_key = open.is_map && !is_value;
            if is_value {
                out.push(b':');
            } else if open.started {
                out.push(b',');
            }
            open.started = true;
            open.remaining = open.remaining.saturating_sub(1);
        }

        match d.next()? {
            Item::Null => out.extend_from_slice(b"null"),
            Item::Bool(true) => out.extend_from_slice(b"true"),
            Item::Bool(false) => out.extend_from_slice(b"false"),
            Item::Int(v) => integer(v, out),
            Item::Text(s) => json_string(s, out),
            Item::Bytes(b) => {
                out.extend_from_slice(b"{\"$bytes\":\"");
                base64(b, out);
                out.extend_from_slice(b"\"}");
            }
            Item::Link(link) => {
                out.extend_from_slice(b"{\"$link\":\"b");
                base32(link.as_bytes(), out);
                out.extend_from_slice(b"\"}");
            }
            Item::Array(n) => {
                out.push(b'[');
                open(&mut stack, &mut depth, n, false);
            }
            Item::Map(n) => {
                out.push(b'{');
                // The decoder has checked that two bytes per entry fit in
                // the input, so doubling cannot overflow.
                open(&mut stack, &mut depth, n.saturating_mul(2), true);
            }
        }
        // A key is never the last thing in its map, so nothing closes here.
        if is_key {
            continue;
        }
        // Close everything this item completed.
        while let Some(top) = depth.checked_sub(1).and_then(|i| stack.get(i)) {
            if top.remaining > 0 {
                break;
            }
            out.push(if top.is_map { b'}' } else { b']' });
            depth -= 1;
        }
        if depth == 0 {
            return d.finish();
        }
    }
}

/// Notes a container as open. The decoder has already refused nesting deeper
/// than the stack, so the slot is always there.
fn open(stack: &mut [Open; MAX_DEPTH], depth: &mut usize, remaining: usize, is_map: bool) {
    if let Some(slot) = stack.get_mut(*depth) {
        *slot = Open {
            remaining,
            is_map,
            started: false,
        };
        *depth += 1;
    }
}

fn integer(v: i64, out: &mut Vec<u8>) {
    if v < 0 {
        out.push(b'-');
    }
    // Twenty digits hold any 64-bit magnitude.
    let mut digits = [0u8; 20];
    let mut n = v.unsigned_abs();
    let mut at = digits.len();
    loop {
        at -= 1;
        if let Some(slot) = digits.get_mut(at) {
            // A remainder of a division by ten always fits in a byte.
            *slot = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 || at == 0 {
            break;
        }
    }
    out.extend_from_slice(digits.get(at..).unwrap_or_default());
}

/// Appends `s` to `out` as a JSON string, quoted and escaped.
pub fn json_string(s: &str, out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(b'"');
    for byte in s.bytes() {
        match byte {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            // The other control characters. JSON does not allow them raw.
            0x00..=0x1f => {
                out.extend_from_slice(b"\\u00");
                for nibble in [byte >> 4, byte & 0x0f] {
                    out.push(HEX.get(usize::from(nibble)).copied().unwrap_or(b'0'));
                }
            }
            // Everything else, including every byte of a multi-byte
            // character, goes through as it is. The input is known to be
            // valid UTF-8, so the output is too.
            _ => out.push(byte),
        }
    }
    out.push(b'"');
}

/// Standard base64 without padding, which is what the reference writes.
fn base64(bytes: &[u8], out: &mut Vec<u8>) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut put = |v: u32| out.push(ALPHABET.get((v & 63) as usize).copied().unwrap_or(b'A'));
    for chunk in bytes.chunks(3) {
        let mut group = 0u32;
        for (i, byte) in chunk.iter().enumerate() {
            group |= u32::from(*byte) << (16 - 8 * i);
        }
        // One byte gives two characters, two give three, three give four.
        for i in 0..=chunk.len() {
            put(group >> (18 - 6 * i));
        }
    }
}

/// Lowercase base32 without padding: the string form of a CID, after its `b`.
fn base32(bytes: &[u8], out: &mut Vec<u8>) {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut put = |v: u32| out.push(ALPHABET.get((v & 31) as usize).copied().unwrap_or(b'a'));
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in bytes {
        acc = (acc << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            put(acc >> bits);
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        put(acc << (5 - bits));
    }
}
