//! HTTP's structured fields (RFC 9651), as much of them as signatures need:
//! reading a dictionary, and writing a value in its one normal form.
//!
//! `Signature-Input`, `Signature` and `Accept-Signature` are dictionaries.
//! What a signature covers is not the text that came but the normal form of
//! what was read from it, so reading and writing have to agree with everyone
//! else's to the byte. The rules:
//!
//! - One thing wrong anywhere refuses the whole field.
//! - A key given twice has its last value, in the place of the first. The same
//!   goes for a value's parameters.
//! - `;x` and `;x=?1` are the same, and are written `;x`. Numbers lose the
//!   zeros in front, and byte strings are written with padding.
//!
//! The two kinds of value that RFC 9651 added to its older self, dates and
//! display strings, are refused. No header here has either, and the library
//! the reference uses does not know them.
//!
//! What is read borrows from the field. The RFC says how much a reader has to
//! take at the least, 1,024 members with 256 parameters or items each, and
//! this takes no more, so that looking each key up among the others stays
//! cheap.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

/// The most members a dictionary may have.
const MAX_MEMBERS: usize = 1024;
/// The most items a list may have, and the most parameters anything may.
const MAX_PARTS: usize = 256;

/// The field is not a dictionary, or is a larger one than is read here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Malformed;

/// A field that was read: members with a name each, in order.
#[derive(Debug)]
pub(crate) struct Dictionary<'f>(Vec<(&'f str, Member<'f>)>);

/// What a member of a dictionary is.
#[derive(Debug)]
pub(crate) enum Member<'f> {
    /// One value.
    One(Item<'f>),
    /// Values in brackets.
    List(List<'f>),
}

/// Values in brackets, with parameters of the whole.
#[derive(Debug)]
pub(crate) struct List<'f> {
    /// What is in the brackets.
    items: Vec<Item<'f>>,
    /// What follows them.
    pub(crate) params: Params<'f>,
}

/// A value and its parameters.
#[derive(Debug)]
pub(crate) struct Item<'f> {
    /// The value.
    pub(crate) bare: Bare<'f>,
    /// What follows it.
    pub(crate) params: Params<'f>,
}

/// Parameters, in order. No name is there twice.
#[derive(Debug, Default)]
pub(crate) struct Params<'f>(Vec<(&'f str, Bare<'f>)>);

/// A value alone.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Bare<'f> {
    /// A whole number of at most 15 digits.
    Whole(i64),
    /// A number with a point, in thousandths, which is as fine as they go.
    Thousandths(i64),
    /// What is between the quotes. `\"` and `\\` are left as they came, which
    /// is also how they are written.
    Text(&'f str),
    /// A word without quotes.
    Token(&'f str),
    /// Bytes, given in base64.
    Bytes(Vec<u8>),
    /// True or false.
    Flag(bool),
}

impl<'f> Dictionary<'f> {
    /// Reads a field's value: all its lines, joined by commas. An empty one
    /// has no members, and is not wrong.
    pub(crate) fn read(field: &'f str) -> Result<Dictionary<'f>, Malformed> {
        let mut reader = Reader(field);
        let mut members = Vec::new();
        reader.skip(|b| b == b' ');
        if reader.0.is_empty() {
            return Ok(Dictionary(members));
        }
        loop {
            let key = reader.key()?;
            let member = if !reader.eat(b'=') {
                Member::One(Item {
                    bare: Bare::Flag(true),
                    params: reader.params()?,
                })
            } else if reader.eat(b'(') {
                Member::List(reader.list()?)
            } else {
                Member::One(reader.item()?)
            };
            put(&mut members, key, member, MAX_MEMBERS)?;
            reader.skip(|b| matches!(b, b' ' | b'\t'));
            if reader.0.is_empty() {
                return Ok(Dictionary(members));
            }
            reader.need(b',')?;
            // What comes next has to be a key, so a comma at the end is wrong.
            reader.skip(|b| matches!(b, b' ' | b'\t'));
        }
    }

    /// The member called `key`.
    pub(crate) fn get(&self, key: &str) -> Option<&Member<'f>> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, m)| m)
    }

    /// The lists among the members whose parameter `tag` is the text `tag`,
    /// each with its key. In the headers of signatures a member is one
    /// signature, its key says nothing, and its tag says what it is for.
    pub(crate) fn tagged<'d>(
        &'d self,
        tag: &'d str,
    ) -> impl Iterator<Item = (&'f str, &'d List<'f>)> {
        self.0.iter().filter_map(move |(key, member)| match member {
            Member::List(list) if list.params.text("tag") == Some(tag) => Some((*key, list)),
            _ => None,
        })
    }
}

impl List<'_> {
    /// Whether what is in the brackets is this, in its normal form.
    pub(crate) fn covers(&self, items: &str) -> bool {
        self.brackets() == items
    }

    /// Its normal form, parameters and all.
    pub(crate) fn normal(&self) -> String {
        let mut out = self.brackets();
        self.params.write(&mut out);
        out
    }

    /// The normal form of what is in the brackets, and them.
    fn brackets(&self) -> String {
        let mut out = String::from("(");
        for (n, item) in self.items.iter().enumerate() {
            if n > 0 {
                out.push(' ');
            }
            item.bare.write(&mut out);
            item.params.write(&mut out);
        }
        out.push(')');
        out
    }
}

impl<'f> Params<'f> {
    /// The parameter called `key`.
    pub(crate) fn get(&self, key: &str) -> Option<&Bare<'f>> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// The text of the parameter called `key`, if it is text, with `\"` and
    /// `\\` left in it. Whatever it is compared with here has neither.
    pub(crate) fn text(&self, key: &str) -> Option<&'f str> {
        match self.get(key) {
            Some(Bare::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// Their names.
    pub(crate) fn names(&self) -> impl Iterator<Item = &'f str> {
        self.0.iter().map(|(key, _)| *key)
    }

    /// Whether there are none.
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Appends their normal form.
    fn write(&self, out: &mut String) {
        for (key, value) in &self.0 {
            out.push(';');
            out.push_str(key);
            if *value != Bare::Flag(true) {
                out.push('=');
                value.write(out);
            }
        }
    }
}

impl Bare<'_> {
    /// Appends its normal form.
    fn write(&self, out: &mut String) {
        // Writing to a string does not fail.
        let _ = match self {
            Bare::Whole(n) => write!(out, "{n}"),
            Bare::Thousandths(n) => {
                let sign = if *n < 0 { "-" } else { "" };
                let (whole, part) = (n.unsigned_abs() / 1000, n.unsigned_abs() % 1000);
                let written = write!(out, "{sign}{whole}.{part:03}");
                // No zeros at the end but the first after the point.
                for _ in 0..2 {
                    if out.ends_with('0') {
                        out.pop();
                    }
                }
                written
            }
            Bare::Text(text) => write!(out, "\"{text}\""),
            Bare::Token(token) => write!(out, "{token}"),
            Bare::Bytes(bytes) => {
                out.push(':');
                base64(bytes, out);
                write!(out, ":")
            }
            Bare::Flag(true) => write!(out, "?1"),
            Bare::Flag(false) => write!(out, "?0"),
        };
    }
}

/// Sets `key` to `value`: in the place it has, or at the end if it has none
/// and there are fewer than `most`.
fn put<'f, T>(
    all: &mut Vec<(&'f str, T)>,
    key: &'f str,
    value: T,
    most: usize,
) -> Result<(), Malformed> {
    if let Some((_, there)) = all.iter_mut().find(|(k, _)| *k == key) {
        *there = value;
    } else if all.len() < most {
        all.push((key, value));
    } else {
        return Err(Malformed);
    }
    Ok(())
}

/// What is left of a field while it is read.
struct Reader<'f>(&'f str);

impl<'f> Reader<'f> {
    /// The next byte.
    fn peek(&self) -> Option<u8> {
        self.0.bytes().next()
    }

    /// Takes `byte`, which is ASCII, if it is next.
    fn eat(&mut self, byte: u8) -> bool {
        match self.0.strip_prefix(char::from(byte)) {
            Some(rest) => {
                self.0 = rest;
                true
            }
            None => false,
        }
    }

    /// Takes `byte`, which has to be next.
    fn need(&mut self, byte: u8) -> Result<(), Malformed> {
        self.eat(byte).then_some(()).ok_or(Malformed)
    }

    /// Takes the bytes from here on that `of` says yes to. It says no to all
    /// that are not ASCII.
    fn take(&mut self, of: impl Fn(u8) -> bool) -> &'f str {
        let end = self.0.bytes().position(|b| !(b.is_ascii() && of(b)));
        let (taken, rest) = self
            .0
            .split_at_checked(end.unwrap_or(self.0.len()))
            .unwrap_or(("", self.0));
        self.0 = rest;
        taken
    }

    /// Passes over the bytes from here on that `of` says yes to.
    fn skip(&mut self, of: impl Fn(u8) -> bool) {
        self.take(of);
    }

    /// The name of a member or a parameter.
    fn key(&mut self) -> Result<&'f str, Malformed> {
        if !matches!(self.peek(), Some(b'a'..=b'z' | b'*')) {
            return Err(Malformed);
        }
        Ok(self.take(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'*')))
    }

    /// The rest of a list, after its opening bracket.
    fn list(&mut self) -> Result<List<'f>, Malformed> {
        let mut items = Vec::new();
        loop {
            self.skip(|b| b == b' ');
            if self.eat(b')') {
                let params = self.params()?;
                return Ok(List { items, params });
            }
            if items.len() == MAX_PARTS {
                return Err(Malformed);
            }
            items.push(self.item()?);
            // Two items have to have a space between them.
            if !matches!(self.peek(), Some(b' ' | b')')) {
                return Err(Malformed);
            }
        }
    }

    /// A value and its parameters.
    fn item(&mut self) -> Result<Item<'f>, Malformed> {
        Ok(Item {
            bare: self.bare()?,
            params: self.params()?,
        })
    }

    /// The parameters from here on, of which there may be none.
    fn params(&mut self) -> Result<Params<'f>, Malformed> {
        let mut all = Vec::new();
        while self.eat(b';') {
            self.skip(|b| b == b' ');
            let key = self.key()?;
            let value = if self.eat(b'=') {
                self.bare()?
            } else {
                Bare::Flag(true)
            };
            put(&mut all, key, value, MAX_PARTS)?;
        }
        Ok(Params(all))
    }

    /// A value alone.
    fn bare(&mut self) -> Result<Bare<'f>, Malformed> {
        match self.peek() {
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b'"') => self.text(),
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'*') => {
                Ok(Bare::Token(self.take(|b| {
                    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~:/".contains(&b)
                })))
            }
            Some(b':') => {
                self.eat(b':');
                let text = self.take(|b| b != b':');
                self.need(b':')?;
                from_base64(text).map(Bare::Bytes).ok_or(Malformed)
            }
            Some(b'?') => {
                self.eat(b'?');
                if self.eat(b'1') {
                    Ok(Bare::Flag(true))
                } else {
                    self.need(b'0')?;
                    Ok(Bare::Flag(false))
                }
            }
            _ => Err(Malformed),
        }
    }

    /// A number: up to 15 digits, or up to 12, a point and up to 3.
    fn number(&mut self) -> Result<Bare<'f>, Malformed> {
        let sign = if self.eat(b'-') { -1 } else { 1 };
        let whole = self.take(|b| b.is_ascii_digit());
        // An empty one is no number, and one that is too long is refused here,
        // so the sums below stay far inside 64 bits.
        let value = |digits: &str, most: usize| match digits.len() {
            len if len > most => Err(Malformed),
            _ => digits.parse::<i64>().map_err(|_| Malformed),
        };
        if !self.eat(b'.') {
            return Ok(Bare::Whole(sign * value(whole, 15)?));
        }
        let part = self.take(|b| b.is_ascii_digit());
        let scale = [100, 10, 1]
            .get(part.len().wrapping_sub(1))
            .ok_or(Malformed)?;
        let thousandths = value(whole, 12)? * 1000 + value(part, 3)? * scale;
        Ok(Bare::Thousandths(sign * thousandths))
    }

    /// Text in quotes.
    fn text(&mut self) -> Result<Bare<'f>, Malformed> {
        self.need(b'"')?;
        let whole = self.0;
        let mut escaped = false;
        for (at, byte) in whole.bytes().enumerate() {
            match byte {
                b'"' | b'\\' if escaped => escaped = false,
                _ if escaped => return Err(Malformed),
                b'\\' => escaped = true,
                b'"' => {
                    let (text, rest) = whole.split_at_checked(at).ok_or(Malformed)?;
                    self.0 = rest;
                    self.need(b'"')?;
                    return Ok(Bare::Text(text));
                }
                b' '..=b'~' => {}
                _ => return Err(Malformed),
            }
        }
        Err(Malformed)
    }
}

/// Appends `bytes` in standard base64 with padding, as a byte string in a
/// field has it.
pub(crate) fn base64(bytes: &[u8], out: &mut String) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for three in bytes.chunks(3) {
        let mut group = 0u32;
        for (n, byte) in three.iter().enumerate() {
            group |= u32::from(*byte) << (16 - 8 * n);
        }
        for n in 0..4 {
            // One byte gives two characters, two give three, three give four.
            let six = ALPHABET.get((group >> (18 - 6 * n) & 63) as usize);
            out.push(match six {
                Some(c) if n <= three.len() => char::from(*c),
                _ => '=',
            });
        }
    }
}

/// Reads standard base64. The RFC asks readers to do without the padding, or
/// with bits left over at the end that are not zero, where a sender got those
/// wrong, and what such a one meant is not in doubt. Padding in part, or
/// anywhere but at the end, is refused.
fn from_base64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    let padding = text.len() - body.len();
    // One character over is less than a byte. None over needs no padding.
    match body.len() % 4 {
        1 => return None,
        0 if padding > 0 => return None,
        over if padding > 0 && over + padding != 4 => return None,
        _ => {}
    }
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    let (mut held, mut bits) = (0u32, 0u32);
    for c in body.bytes() {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = (held & 0xff) << 6 | u32::from(six);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{Rng, damage, vectors};
    use alloc::format;
    use alloc::string::ToString;

    /// The normal form of a whole dictionary, which only tests write.
    fn normal(dictionary: &Dictionary<'_>) -> String {
        let mut out = String::new();
        for (key, member) in &dictionary.0 {
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(key);
            match member {
                Member::One(Item {
                    bare: Bare::Flag(true),
                    params,
                }) => params.write(&mut out),
                Member::One(item) => {
                    out.push('=');
                    item.bare.write(&mut out);
                    item.params.write(&mut out);
                }
                Member::List(list) => {
                    out.push('=');
                    out.push_str(&list.normal());
                }
            }
        }
        out
    }

    /// Fields that RFC 9651 reads in another way than the reference's library,
    /// with what the RFC makes of each. This follows the RFC.
    const RFC: [(&str, Option<&str>); 8] = [
        ("a=1.0", Some("a=1.0")),
        ("a=-0.0", Some("a=0.0")),
        ("a=100.000", Some("a=100.0")),
        ("a=:YQ:", Some("a=:YQ==:")),
        ("a=:YR==:", Some("a=:YQ==:")),
        ("a=:Y:", None),
        ("a=:=:", None),
        ("a=:YQ==YQ==:", None),
    ];

    #[test]
    fn every_field_is_read_as_the_reference_reads_it_or_as_the_rfc_does() {
        let file = vectors("structured-fields.json");
        let cases = file["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 109);
        let mut by_the_rfc = 0;
        for case in cases {
            let input = case["input"].as_str().unwrap();
            let ours = Dictionary::read(input).ok().map(|d| normal(&d));
            match RFC.iter().find(|(field, _)| *field == input) {
                Some((_, want)) => {
                    assert_eq!(ours.as_deref(), *want, "{input:?}");
                    assert!(case["rfc9651"].is_string(), "{input:?}");
                    by_the_rfc += 1;
                }
                None => assert_eq!(ours.as_deref(), case["canonical"].as_str(), "{input:?}"),
            }
        }
        assert_eq!(by_the_rfc, RFC.len());
    }

    #[test]
    fn a_normal_form_is_its_own_normal_form() {
        for case in vectors("structured-fields.json")["cases"]
            .as_array()
            .unwrap()
        {
            let input = case["input"].as_str().unwrap();
            let Ok(read) = Dictionary::read(input) else {
                continue;
            };
            let once = normal(&read);
            let again = Dictionary::read(&once).map(|d| normal(&d));
            assert_eq!(again.as_deref(), Ok(once.as_str()), "{input:?}");
        }
    }

    #[test]
    fn it_reads_as_much_as_the_rfc_asks_for_and_no_more() {
        let many = |n: usize, by: &str| {
            let all: Vec<String> = (0..n).map(|n| format!("k{n}")).collect();
            all.join(by)
        };
        assert!(Dictionary::read(&many(1024, ",")).is_ok());
        assert!(Dictionary::read(&many(1025, ",")).is_err());
        assert!(Dictionary::read(&format!("a;{}", many(256, ";"))).is_ok());
        assert!(Dictionary::read(&format!("a;{}", many(257, ";"))).is_err());
        assert!(Dictionary::read(&format!("a=({})", many(256, " "))).is_ok());
        assert!(Dictionary::read(&format!("a=({})", many(257, " "))).is_err());
        // The same key over and over is one.
        assert!(Dictionary::read("a,".repeat(5000).trim_end_matches(',')).is_ok());
    }

    #[test]
    fn a_list_is_found_by_a_tag_that_is_text() {
        let field =
            r#"a=();tag="x", b=();tag=x, c=1;tag="x", d=();tag="X", e=("y");tag="x";n=1, f"#;
        let read = Dictionary::read(field).unwrap();
        let found: Vec<_> = read.tagged("x").map(|(key, l)| (key, l.normal())).collect();
        assert_eq!(
            found,
            [
                ("a", String::from(r#"();tag="x""#)),
                ("e", String::from(r#"("y");tag="x";n=1"#))
            ]
        );
    }

    #[test]
    fn base64_goes_there_and_back() {
        let mut rng = Rng::new(2);
        for len in 0..70usize {
            let bytes: Vec<u8> = rng.bytes(len);
            let mut text = String::new();
            base64(&bytes, &mut text);
            assert_eq!(text.len(), len.div_ceil(3) * 4);
            assert_eq!(from_base64(&text), Some(bytes.clone()));
            assert_eq!(from_base64(text.trim_end_matches('=')), Some(bytes));
        }
        for bad in [
            "====", "AAAA====", "A", "=", "==", "AA=", "AAA==", "AAAA=", "AA==AA==", "A=AA",
            "A A=", "AA-_",
        ] {
            assert_eq!(from_base64(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_damaged_field_is_refused_or_has_a_normal_form() {
        let whole = r#"sig=("authorization" "a";sf);created=17;keyid="did:key:z\"";x=:AAEC:, b=?0;c=1.25, d"#;
        let mut rng = Rng::new(3);
        let mut read = 0;
        for _ in 0..40_000 {
            let bytes = damage(&mut rng, whole.as_bytes(), b" \t,;=()\":\\?-.*a1A\xc3\xa9");
            let text = String::from_utf8_lossy(&bytes);
            if let Ok(dictionary) = Dictionary::read(&text) {
                read += 1;
                let once = normal(&dictionary);
                let again = Dictionary::read(&once).map(|d| normal(&d));
                assert_eq!(again.as_deref(), Ok(once.as_str()), "{text:?}");
            }
        }
        // Enough of both that the test means something.
        assert!((4_000..36_000).contains(&read), "{read}");
    }
}
