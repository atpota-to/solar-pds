//! Reading JSON into the atproto data model.
//!
//! The JSON form is atproto's: `{"$link": "<cid>"}` is a link and
//! `{"$bytes": "<base64>"}` is a byte string. An object that holds either of
//! those keys and anything else, or holds one with a value of the wrong kind,
//! is refused, as the official data model vectors require.
//!
//! The data model has no floating-point numbers. A number is accepted if its
//! value is a whole number that fits in 64 bits, however it is written: the
//! official vectors count `123.0` as valid, so `1.5e1` is 15 here as well.
//!
//! What comes back is a [`Value`], which [`Value::encode`] turns into
//! canonical DRISL. Parsing builds the whole tree in memory, so the caller
//! limits the size of the input.

use crate::cid::Cid;
use crate::decode::MAX_DEPTH;
use crate::value::{Key, Map, Value};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// Why some JSON could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonError {
    /// The byte offset in the input where the problem was found.
    pub at: usize,
    /// What the problem is.
    pub kind: JsonErrorKind,
}

/// The kinds of [`JsonError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonErrorKind {
    /// The input is not valid UTF-8.
    Utf8,
    /// The input is not JSON.
    Syntax,
    /// Something follows the value.
    TrailingData,
    /// Arrays and objects nest more deeply than [`MAX_DEPTH`].
    TooDeep,
    /// A number is not a whole number, or does not fit in 64 bits.
    NotAnInteger,
    /// An object has the same key twice.
    DuplicateKey,
    /// A string holds half of a UTF-16 surrogate pair, which no UTF-8 text
    /// can hold.
    LoneSurrogate,
    /// A `$link` object is not exactly `{"$link": "<cid>"}` with a valid CID.
    BadLink,
    /// A `$bytes` object is not exactly `{"$bytes": "<base64>"}`.
    BadBytes,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            JsonErrorKind::Utf8 => "the input is not valid UTF-8",
            JsonErrorKind::Syntax => "not valid JSON",
            JsonErrorKind::TrailingData => "something follows the value",
            JsonErrorKind::TooDeep => "nested too deeply",
            JsonErrorKind::NotAnInteger => {
                "a number that is not a whole number that fits in 64 bits"
            }
            JsonErrorKind::DuplicateKey => "an object has the same key twice",
            JsonErrorKind::LoneSurrogate => "a string holds half of a surrogate pair",
            JsonErrorKind::BadLink => "a $link must be the only key, and a valid CID",
            JsonErrorKind::BadBytes => "$bytes must be the only key, and valid base64",
        };
        write!(f, "{what} (at byte {})", self.at)
    }
}

impl core::error::Error for JsonError {}

/// Reads one JSON value, with nothing but whitespace around it.
pub fn from_json(json: &[u8]) -> Result<Value, JsonError> {
    read(json, false)
}

/// Reads JSON that is not atproto's, as the operations of a `did:plc` are: `$link` and
/// `$bytes` are names as any others there, and half of a surrogate pair is the replacement
/// character, which is what stands for it wherever such text is written as UTF-8.
pub fn from_plain_json(json: &[u8]) -> Result<Value, JsonError> {
    read(json, true)
}

fn read(json: &[u8], is_plain: bool) -> Result<Value, JsonError> {
    if let Err(e) = core::str::from_utf8(json) {
        return Err(JsonError {
            at: e.valid_up_to(),
            kind: JsonErrorKind::Utf8,
        });
    }
    let mut p = Parser {
        input: json,
        at: 0,
        is_plain,
    };
    p.space();
    let value = p.value(0)?;
    p.space();
    if p.at != json.len() {
        return Err(p.fail(JsonErrorKind::TrailingData));
    }
    Ok(value)
}

struct Parser<'a> {
    input: &'a [u8],
    at: usize,
    /// See [`from_plain_json`].
    is_plain: bool,
}

impl Parser<'_> {
    fn fail(&self, kind: JsonErrorKind) -> JsonError {
        JsonError { at: self.at, kind }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), JsonError> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(self.fail(JsonErrorKind::Syntax))
        }
    }

    fn word(&mut self, word: &[u8], value: Value) -> Result<Value, JsonError> {
        if self.input.get(self.at..self.at + word.len()) == Some(word) {
            self.at += word.len();
            Ok(value)
        } else {
            Err(self.fail(JsonErrorKind::Syntax))
        }
    }

    // Recursion is bounded by `depth`, which is checked before every array
    // and object.
    fn value(&mut self, depth: usize) -> Result<Value, JsonError> {
        match self.peek() {
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => Ok(Value::Text(self.string()?)),
            Some(b't') => self.word(b"true", Value::Bool(true)),
            Some(b'f') => self.word(b"false", Value::Bool(false)),
            Some(b'n') => self.word(b"null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.fail(JsonErrorKind::Syntax)),
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, JsonError> {
        if depth > MAX_DEPTH {
            return Err(self.fail(JsonErrorKind::TooDeep));
        }
        self.expect(b'[')?;
        self.space();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value(depth)?);
            self.space();
            match self.peek() {
                Some(b',') => {
                    self.at += 1;
                    self.space();
                }
                Some(b']') => {
                    self.at += 1;
                    // An array grows by doubling; what it does not use is
                    // given back.
                    items.shrink_to_fit();
                    return Ok(Value::Array(items));
                }
                _ => return Err(self.fail(JsonErrorKind::Syntax)),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, JsonError> {
        if depth > MAX_DEPTH {
            return Err(self.fail(JsonErrorKind::TooDeep));
        }
        let start = self.at;
        self.expect(b'{')?;
        self.space();
        let mut entries = Vec::new();
        let mut key_places = Vec::new();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Value::Map(Map::new()));
        }
        loop {
            if self.peek() != Some(b'"') {
                return Err(self.fail(JsonErrorKind::Syntax));
            }
            let key_at = self.at;
            let key = self.string()?;
            self.space();
            self.expect(b':')?;
            self.space();
            let value = self.value(depth)?;
            entries.push((Key(key), value));
            key_places.push(key_at);
            self.space();
            match self.peek() {
                Some(b',') => {
                    self.at += 1;
                    self.space();
                }
                Some(b'}') => {
                    self.at += 1;
                    break;
                }
                _ => return Err(self.fail(JsonErrorKind::Syntax)),
            }
        }
        // Sorted once, and checked for a key given twice.
        let map = match Map::from_entries(entries) {
            Ok(map) => map,
            Err(repeated) => {
                return Err(JsonError {
                    at: self.second_place_of(&repeated.0, &key_places, start),
                    kind: JsonErrorKind::DuplicateKey,
                });
            }
        };
        if self.is_plain {
            return Ok(Value::Map(map));
        }
        special(map).map_err(|kind| JsonError { at: start, kind })
    }

    /// Where a repeated key appears for the second time, for the error.
    fn second_place_of(&self, key: &str, places: &[usize], fallback: usize) -> usize {
        let mut seen = 0;
        for &at in places {
            let mut p = Parser { at, ..*self };
            if p.string().is_ok_and(|k| k == key) {
                seen += 1;
                if seen == 2 {
                    return at;
                }
            }
        }
        fallback
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let mut value = 0u32;
        for _ in 0..4 {
            let digit = self
                .peek()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or_else(|| self.fail(JsonErrorKind::Syntax))?;
            value = value * 16 + digit;
            self.at += 1;
        }
        Ok(value)
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            // Copy the plain run up to the next quote, escape or control
            // character in one go. The input is known to be UTF-8, and the
            // run ends on an ASCII byte, so it is whole characters.
            let run_end = self
                .input
                .get(self.at..)
                .and_then(|rest| {
                    rest.iter()
                        .position(|&b| b == b'"' || b == b'\\' || b < 0x20)
                })
                .map(|n| self.at + n)
                .ok_or_else(|| self.fail(JsonErrorKind::Syntax))?;
            let run = self
                .input
                .get(self.at..run_end)
                .and_then(|run| core::str::from_utf8(run).ok())
                .ok_or_else(|| self.fail(JsonErrorKind::Utf8))?;
            out.push_str(run);
            self.at = run_end;
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.at += 1;
                    let escaped = self
                        .peek()
                        .ok_or_else(|| self.fail(JsonErrorKind::Syntax))?;
                    self.at += 1;
                    let c = match escaped {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.unicode_escape()?,
                        _ => {
                            self.at -= 1;
                            return Err(self.fail(JsonErrorKind::Syntax));
                        }
                    };
                    out.push(c);
                }
                // A control character must be escaped.
                _ => return Err(self.fail(JsonErrorKind::Syntax)),
            }
        }
    }

    /// The character of a `\u` escape, the `\u` already read. A surrogate
    /// must be followed by its other half.
    fn unicode_escape(&mut self) -> Result<char, JsonError> {
        let at = self.at;
        let first = self.hex4()?;
        let after = self.at;
        let mut code = first;
        if (0xd800..=0xdbff).contains(&first)
            && self.input.get(self.at..self.at + 2) == Some(b"\\u".as_slice())
        {
            self.at += 2;
            let second = self.hex4()?;
            if (0xdc00..=0xdfff).contains(&second) {
                code = 0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00);
            }
        }
        match char::from_u32(code) {
            Some(c) => Ok(c),
            None if self.is_plain => {
                // What follows may be a character of its own.
                self.at = after;
                Ok(char::REPLACEMENT_CHARACTER)
            }
            None => Err(JsonError {
                at,
                kind: JsonErrorKind::LoneSurrogate,
            }),
        }
    }

    /// A number, which must have a whole value that fits in 64 bits.
    fn number(&mut self) -> Result<Value, JsonError> {
        let start = self.at;
        let not_integer = JsonError {
            at: start,
            kind: JsonErrorKind::NotAnInteger,
        };
        let negative = self.peek() == Some(b'-');
        if negative {
            self.at += 1;
        }
        // The digits of the number with the point taken out, and how many of
        // them came after the point.
        let int_start = self.at;
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.at += 1;
                }
            }
            _ => return Err(self.fail(JsonErrorKind::Syntax)),
        }
        let int_digits = self.input.get(int_start..self.at).unwrap_or_default();
        let mut frac_digits: &[u8] = &[];
        if self.peek() == Some(b'.') {
            self.at += 1;
            let frac_start = self.at;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.at += 1;
            }
            if self.at == frac_start {
                return Err(self.fail(JsonErrorKind::Syntax));
            }
            frac_digits = self.input.get(frac_start..self.at).unwrap_or_default();
        }
        // The exponent, held to a bound past the length of any input there
        // could be, so that it cannot overflow and the digits cannot offset
        // it back into range.
        let mut exponent: i64 = 0;
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            let exp_negative = match self.peek() {
                Some(b'-') => {
                    self.at += 1;
                    true
                }
                Some(b'+') => {
                    self.at += 1;
                    false
                }
                _ => false,
            };
            let exp_start = self.at;
            while let Some(d @ b'0'..=b'9') = self.peek() {
                exponent = (exponent * 10 + i64::from(d - b'0')).min(1 << 40);
                self.at += 1;
            }
            if self.at == exp_start {
                return Err(self.fail(JsonErrorKind::Syntax));
            }
            if exp_negative {
                exponent = -exponent;
            }
        }

        // The digits, without leading zeros, and the power of ten that
        // scales them.
        let digits: Vec<u8> = int_digits
            .iter()
            .chain(frac_digits)
            .copied()
            .skip_while(|&d| d == b'0')
            .collect();
        let mut scale = exponent - frac_digits.len() as i64;
        if digits.is_empty() {
            // Zero, however written, and with any sign.
            return Ok(Value::Int(0));
        }
        let mut kept = digits.as_slice();
        if scale < 0 {
            // The digits that fall after the point must all be zero.
            let cut = usize::try_from(-scale).unwrap_or(usize::MAX);
            if cut >= kept.len() {
                return Err(not_integer);
            }
            let (whole, fraction) = kept.split_at(kept.len() - cut);
            if fraction.iter().any(|&d| d != b'0') {
                return Err(not_integer);
            }
            kept = whole;
            scale = 0;
        }
        // At most 19 digits fit in 64 bits.
        if kept.len() as i64 + scale > 19 {
            return Err(not_integer);
        }
        let mut magnitude: u64 = 0;
        for &d in kept {
            magnitude = magnitude * 10 + u64::from(d - b'0');
        }
        for _ in 0..scale {
            magnitude = magnitude.checked_mul(10).ok_or(not_integer)?;
        }
        let value = if negative {
            0i64.checked_sub_unsigned(magnitude).ok_or(not_integer)?
        } else {
            i64::try_from(magnitude).map_err(|_| not_integer)?
        };
        Ok(Value::Int(value))
    }
}

/// Turns `{"$link": ...}` and `{"$bytes": ...}` into what they stand for,
/// and leaves any other object as a map.
fn special(map: Map) -> Result<Value, JsonErrorKind> {
    let link = map.get("$link");
    let bytes = map.get("$bytes");
    match (link, bytes) {
        (None, None) => Ok(Value::Map(map)),
        (Some(Value::Text(text)), None) if map.len() == 1 => Cid::parse(text)
            .map(|cid| Value::Link(Vec::from(cid.as_bytes().as_slice())))
            .map_err(|_| JsonErrorKind::BadLink),
        (Some(_), _) => Err(JsonErrorKind::BadLink),
        (None, Some(Value::Text(text))) if map.len() == 1 => base64(text)
            .map(Value::Bytes)
            .ok_or(JsonErrorKind::BadBytes),
        (None, Some(_)) => Err(JsonErrorKind::BadBytes),
    }
}

/// Decodes standard base64, with or without padding. Anything outside the
/// alphabet is refused, and so are leftover bits that are not zero, so that
/// each byte string has one spelling.
fn base64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    let padding = text.len() - body.len();
    if padding > 2 || (padding > 0 && !text.len().is_multiple_of(4)) || body.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in body.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (acc == 0).then_some(out)
}
