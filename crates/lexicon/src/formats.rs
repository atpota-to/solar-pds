//! The string formats Lexicon names, checked as the reference's record
//! validation (`@atproto/lex-schema`) checks them, and against the official
//! syntax vectors. Where the two disagree, the difference is said where the
//! format is checked.

use alloc::collections::BTreeSet;
use solarpds_syntax::{
    AtIdentifier, Did, Handle, Nsid, RecordKey, SpaceRef, Tid, space_record_uri,
};

/// Whether `s` is in the named format. An unknown format is no constraint.
pub fn check(format: &str, s: &str) -> bool {
    match format {
        "datetime" => datetime(s),
        "uri" => uri(s),
        "at-uri" => at_uri(s),
        "did" => Did::new(s).is_ok(),
        "handle" => Handle::new(s).is_ok(),
        "at-identifier" => AtIdentifier::new(s).is_ok(),
        "nsid" => Nsid::new(s).is_ok(),
        "cid" => cid(s),
        "language" => language(s),
        "tid" => Tid::parse(s).is_ok(),
        "record-key" => RecordKey::new(s).is_ok(),
        // The reference lets a fragment through here, and then refuses the
        // value where it is used.
        "space-ref" => SpaceRef::new(s).is_ok(),
        _ => true,
    }
}

fn digits(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// RFC 3339 with a time zone, `Z` or `±hh:mm` but not `-00:00`, as atproto
/// has it; then as JavaScript's `Date` takes it, which the reference relies
/// on: a day up to 31 in any month (it rolls over), no leap second, and a
/// year from 0 to 9999 once the offset is applied.
pub fn datetime(s: &str) -> bool {
    if s.len() > 64 || s.ends_with("-00:00") || !s.is_ascii() {
        return false;
    }
    let b = s.as_bytes();
    // YYYY-MM-DDTHH:MM:SS
    if b.len() < 20
        || b.get(4) != Some(&b'-')
        || b.get(7) != Some(&b'-')
        || b.get(10) != Some(&b'T')
        || b.get(13) != Some(&b':')
        || b.get(16) != Some(&b':')
    {
        return false;
    }
    let part = |from: usize, to: usize| s.get(from..to).and_then(digits);
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        part(0, 4),
        part(5, 7),
        part(8, 10),
        part(11, 13),
        part(14, 16),
        part(17, 19),
    ) else {
        return false;
    };
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return false;
    }
    let mut rest = s.get(19..).unwrap_or_default();
    if let Some(fraction) = rest.strip_prefix('.') {
        let n = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return false;
        }
        rest = fraction.get(n..).unwrap_or_default();
    }
    let offset_minutes: i64 = match rest {
        "Z" => 0,
        _ => {
            let sign = match rest.as_bytes().first() {
                Some(b'+') => 1,
                Some(b'-') => -1,
                _ => return false,
            };
            let zone = rest.get(1..).unwrap_or_default();
            if zone.len() != 5 || zone.as_bytes().get(2) != Some(&b':') {
                return false;
            }
            let (Some(h), Some(m)) = (
                zone.get(0..2).and_then(digits),
                zone.get(3..5).and_then(digits),
            ) else {
                return false;
            };
            if h > 23 || m > 59 {
                return false;
            }
            sign * i64::from(h * 60 + m)
        }
    };
    // The year once the offset is applied: only the first and last minutes
    // of the range can cross it.
    let minute_of_year_start = i64::from(hour * 60 + minute) - offset_minutes;
    if year == 0 && month == 1 && day == 1 && minute_of_year_start < 0 {
        return false;
    }
    if year == 9999 && month == 12 && day == 31 && minute_of_year_start >= 24 * 60 {
        return false;
    }
    true
}

/// A URI: a scheme, a colon, and something with no white space, at most 8
/// KiB, as the reference has it.
pub fn uri(s: &str) -> bool {
    if s.len() > 8192 {
        return false;
    }
    let Some((scheme, rest)) = s.split_once(':') else {
        return false;
    };
    let scheme_ok = scheme
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b));
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    scheme_ok
        && rest
            .chars()
            .next()
            .is_some_and(|c| c != '/' && !c.is_whitespace())
        && !rest.chars().any(char::is_whitespace)
}

/// An AT URI, strictly, as record validation has it: `at://`, a DID or a
/// handle, then perhaps a collection's NSID and a record key; no query, no
/// trailing slash; a fragment only as a JSON pointer. Or, with the same rule
/// for a fragment, the name of a space or of a record in one, which starts with
/// `at:space/` and has only DIDs in it.
pub fn at_uri(s: &str) -> bool {
    if s.len() > 8192
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~:@!$&'()*+,;=%/\\[]#?-".contains(&b))
    {
        return false;
    }
    let (path, fragment) = match s.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment)),
        None => (s, None),
    };
    if path.contains('?') {
        return false;
    }
    if let Some(fragment) = fragment
        && !(fragment.starts_with('/')
            && fragment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._~:@!$&')(*+,;=%[]/-".contains(&b)))
    {
        return false;
    }
    if path.starts_with("at:space/") {
        return SpaceRef::new(path).is_ok() || space_record_uri(path).is_some();
    }
    let Some(path) = path.strip_prefix("at://") else {
        return false;
    };
    let mut parts = path.split('/');
    let authority = parts.next().unwrap_or_default();
    if AtIdentifier::new(authority).is_err() {
        return false;
    }
    match (parts.next(), parts.next(), parts.next()) {
        (None, ..) => true,
        (Some(collection), None, _) => Nsid::new(collection).is_ok(),
        (Some(collection), Some(rkey), None) => {
            Nsid::new(collection).is_ok() && RecordKey::new(rkey).is_ok()
        }
        _ => false,
    }
}

/// A CID as a string. As the reference checks it, the string must be the
/// CID's own form: CIDv1 in lowercase base32, whatever its codec and hash.
/// The official vectors also take CIDv1 in other bases, which the
/// reference, and so this, refuses; and they refuse CIDv0, which the
/// reference takes and this does not.
pub fn cid(s: &str) -> bool {
    let Some(body) = s.strip_prefix('b') else {
        return false;
    };
    let mut bytes = alloc::vec::Vec::with_capacity(body.len() * 5 / 8);
    let (mut acc, mut have) = (0u32, 0u32);
    for c in body.bytes() {
        let value = match c {
            b'a'..=b'z' => c - b'a',
            b'2'..=b'7' => c - b'2' + 26,
            _ => return false,
        };
        acc = (acc << 5) | u32::from(value);
        have += 5;
        if have >= 8 {
            have -= 8;
            bytes.push((acc >> have) as u8);
            acc &= (1 << have) - 1;
        }
    }
    if acc != 0 {
        return false;
    }
    let mut at = 0;
    let mut varint = || -> Option<u64> {
        let (n, used) = solarpds_drisl::varint::read(bytes.get(at..)?)?;
        at += used;
        Some(n)
    };
    let (Some(1), Some(_codec), Some(_hash), Some(length)) =
        (varint(), varint(), varint(), varint())
    else {
        return false;
    };
    usize::try_from(length).is_ok_and(|length| at + length == bytes.len() && length > 0)
}

/// A language tag, as BCP 47 writes them and the reference checks them: a
/// primary language of two or three lowercase letters, or one of the
/// grandfathered tags, or a private-use tag; no variant or extension
/// singleton twice.
pub fn language(s: &str) -> bool {
    const GRANDFATHERED: [&str; 26] = [
        "en-GB-oed",
        "i-ami",
        "i-bnn",
        "i-default",
        "i-enochian",
        "i-hak",
        "i-klingon",
        "i-lux",
        "i-mingo",
        "i-navajo",
        "i-pwn",
        "i-tao",
        "i-tay",
        "i-tsu",
        "sgn-BE-FR",
        "sgn-BE-NL",
        "sgn-CH-DE",
        "art-lojban",
        "cel-gaulish",
        "no-bok",
        "no-nyn",
        "zh-guoyu",
        "zh-hakka",
        "zh-min",
        "zh-min-nan",
        "zh-xiang",
    ];
    if GRANDFATHERED.contains(&s) {
        return true;
    }
    let tags: alloc::vec::Vec<&str> = s.split('-').collect();
    let alpha = |t: &str, lo: usize, hi: usize| {
        (lo..=hi).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphabetic())
    };
    let alnum = |t: &str, lo: usize, hi: usize| {
        (lo..=hi).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    let private = |rest: &[&str]| !rest.is_empty() && rest.iter().all(|t| alnum(t, 1, 8));
    let Some((&first, rest)) = tags.split_first() else {
        return false;
    };
    if first.eq_ignore_ascii_case("x") {
        return private(rest);
    }
    // The primary language: two or three letters, lowercase, as the
    // reference requires beyond BCP 47's own syntax.
    if !(alpha(first, 2, 3) && first.bytes().all(|b| b.is_ascii_lowercase())) {
        return false;
    }
    let mut i = 1;
    let mut extlangs = 0;
    while extlangs < 3 && tags.get(i).is_some_and(|t| alpha(t, 3, 3)) {
        i += 1;
        extlangs += 1;
    }
    if tags.get(i).is_some_and(|t| alpha(t, 4, 4)) {
        i += 1;
    }
    if tags
        .get(i)
        .is_some_and(|t| alpha(t, 2, 2) || (t.len() == 3 && t.bytes().all(|b| b.is_ascii_digit())))
    {
        i += 1;
    }
    // A set, not a list: a record may be a million bytes, and nothing says how
    // long a tag in it may be. Compared with all those before it, each of a
    // few hundred thousand variants would keep the server busy for minutes.
    let mut variants: BTreeSet<[u8; 8]> = BTreeSet::new();
    while let Some(t) = tags.get(i) {
        let variant = alnum(t, 5, 8)
            || (t.len() == 4
                && t.bytes().next().is_some_and(|b| b.is_ascii_digit())
                && alnum(t, 4, 4));
        if !variant {
            break;
        }
        // A variant has at most eight letters and digits, so none of these
        // zeros is part of one.
        let mut lower = [0; 8];
        for (to, from) in lower.iter_mut().zip(t.bytes()) {
            *to = from.to_ascii_lowercase();
        }
        if !variants.insert(lower) {
            return false;
        }
        i += 1;
    }
    let mut singletons: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
    while let Some(t) = tags.get(i) {
        let singleton = t.len() == 1
            && t.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
            && !t.eq_ignore_ascii_case("x");
        if !singleton {
            break;
        }
        let lower = t.bytes().next().unwrap_or_default().to_ascii_lowercase();
        if singletons.contains(&lower) {
            return false;
        }
        singletons.push(lower);
        i += 1;
        let start = i;
        while tags.get(i).is_some_and(|t| alnum(t, 2, 8)) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    if tags.get(i).is_some_and(|t| t.eq_ignore_ascii_case("x")) {
        return private(tags.get(i + 1..).unwrap_or_default());
    }
    i == tags.len()
}
