//! The decoder must accept the one canonical encoding of each value and
//! refuse every other way of writing it.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_drisl::{Cid, Decoder, Encoder, ErrorKind, Item, Value, validate};
use solarpds_testkit::hex;

fn kind(h: &str) -> Result<(), ErrorKind> {
    validate(&hex(h)).map_err(|e| e.kind)
}

fn int(h: &str) -> i64 {
    match Value::decode(&hex(h)).unwrap() {
        Value::Int(i) => i,
        other => panic!("{h}: not an integer: {other:?}"),
    }
}

fn link_hex(cid_bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0xd8, 0x2a, 0x58, cid_bytes.len() as u8 + 1, 0x00];
    out.extend_from_slice(cid_bytes);
    out
}

#[test]
fn integers_shortest_form_only() {
    assert_eq!(int("00"), 0);
    assert_eq!(int("17"), 23);
    assert_eq!(int("1818"), 24);
    assert_eq!(int("18ff"), 255);
    assert_eq!(int("190100"), 256);
    assert_eq!(int("1a00010000"), 65_536);
    assert_eq!(int("1b0000000100000000"), 1 << 32);
    assert_eq!(int("1b7fffffffffffffff"), i64::MAX);
    assert_eq!(int("20"), -1);
    assert_eq!(int("3818"), -25);
    assert_eq!(int("3b7fffffffffffffff"), i64::MIN);

    for h in [
        "1817",
        "1800",
        "1900ff",
        "190000",
        "1a0000ffff",
        "1b00000000ffffffff",
        "3817",
    ] {
        assert_eq!(kind(h), Err(ErrorKind::NonMinimal), "{h}");
    }
    // One past each end of the signed 64-bit range.
    assert_eq!(
        kind("1b8000000000000000"),
        Err(ErrorKind::IntegerOutOfRange)
    );
    assert_eq!(
        kind("3b8000000000000000"),
        Err(ErrorKind::IntegerOutOfRange)
    );
    assert_eq!(
        kind("1bffffffffffffffff"),
        Err(ErrorKind::IntegerOutOfRange)
    );
}

#[test]
fn reserved_and_indefinite() {
    for h in [
        "1c", "1d", "1e", "3c", "5d", "7e", "9c", "bd", "dc", "fc", "fd", "fe",
    ] {
        assert_eq!(kind(h), Err(ErrorKind::Reserved), "{h}");
    }
    for h in [
        "1f",
        "3f",
        "5f",
        "7f",
        "9f",
        "bf",
        "df",
        "ff",
        "9f00ff",
        "bf616100ff",
    ] {
        assert_eq!(kind(h), Err(ErrorKind::IndefiniteLength), "{h}");
    }
}

#[test]
fn simple_values_and_floats() {
    assert_eq!(Value::decode(&hex("f4")).unwrap(), Value::Bool(false));
    assert_eq!(Value::decode(&hex("f5")).unwrap(), Value::Bool(true));
    assert_eq!(Value::decode(&hex("f6")).unwrap(), Value::Null);
    for h in ["f7", "e0", "f3", "f8ff", "f820"] {
        assert_eq!(kind(h), Err(ErrorKind::UnsupportedSimple), "{h}");
    }
    // 1.0 as a half, a single and a double; NaN; and 0.0.
    for h in [
        "f93c00",
        "fa3f800000",
        "fb3ff0000000000000",
        "f97e00",
        "fb0000000000000000",
    ] {
        assert_eq!(kind(h), Err(ErrorKind::Float), "{h}");
    }
}

#[test]
fn strings() {
    assert_eq!(
        Value::decode(&hex("60")).unwrap(),
        Value::Text(String::new())
    );
    assert_eq!(
        Value::decode(&hex("6161")).unwrap(),
        Value::Text("a".into())
    );
    assert_eq!(Value::decode(&hex("40")).unwrap(), Value::Bytes(vec![]));
    assert_eq!(
        Value::decode(&hex("42c328")).unwrap(),
        Value::Bytes(vec![0xc3, 0x28])
    );
    // The same two bytes are not valid UTF-8.
    assert_eq!(kind("62c328"), Err(ErrorKind::InvalidUtf8));
    // A lone surrogate, encoded the way some JSON libraries leak them.
    assert_eq!(kind("63eda080"), Err(ErrorKind::InvalidUtf8));
    assert_eq!(kind("6261"), Err(ErrorKind::UnexpectedEnd));
    assert_eq!(kind("780161"), Err(ErrorKind::NonMinimal));
}

#[test]
fn map_keys() {
    assert!(kind("a0").is_ok());
    assert!(kind("a1616101").is_ok());
    assert!(kind("a2616101616202").is_ok());
    // Shorter keys sort first, whatever their letters: "b" before "aa".
    assert!(kind("a261620162616102").is_ok());
    assert_eq!(kind("a262616101616202"), Err(ErrorKind::KeyOrder));
    assert_eq!(kind("a2616201616102"), Err(ErrorKind::KeyOrder));
    // The same key twice.
    assert_eq!(kind("a2616101616102"), Err(ErrorKind::KeyOrder));
    // Keys that are an integer, a byte string, a null, an array.
    for h in ["a10101", "a1416101", "a1f601", "a1808001"] {
        assert_eq!(kind(h), Err(ErrorKind::NonStringKey), "{h}");
    }
    // Order is checked inside nested maps and inside arrays too.
    assert_eq!(kind("a16161a2616201616102"), Err(ErrorKind::KeyOrder));
    assert_eq!(kind("81a2616201616102"), Err(ErrorKind::KeyOrder));
    // Sibling maps each start afresh.
    assert!(kind("82a1616201a1616102").is_ok());
}

#[test]
fn tags_and_links() {
    let cid = Cid::of_drisl(b"\xa0");
    let good = link_hex(cid.as_bytes());
    assert_eq!(
        Value::decode(&good).unwrap(),
        Value::Link(cid.as_bytes().to_vec())
    );

    // A date-time string under tag 0, a bignum under tag 2, self-described CBOR.
    assert_eq!(kind("c06161"), Err(ErrorKind::UnsupportedTag));
    assert_eq!(kind("c24101"), Err(ErrorKind::UnsupportedTag));
    assert_eq!(kind("d9d9f700"), Err(ErrorKind::UnsupportedTag));
    // Tag 42 written the long way.
    assert_eq!(kind("d9002a4100"), Err(ErrorKind::NonMinimal));
    // Tag 42 around text, an empty byte string, and only the zero prefix.
    assert_eq!(kind("d82a6161"), Err(ErrorKind::InvalidLink));
    assert_eq!(kind("d82a40"), Err(ErrorKind::InvalidLink));
    assert_eq!(kind("d82a4100"), Err(ErrorKind::InvalidLink));

    // Without the zero prefix.
    let mut no_prefix = vec![0xd8, 0x2a, 0x58, 36];
    no_prefix.extend_from_slice(cid.as_bytes());
    assert_eq!(
        validate(&no_prefix).unwrap_err().kind,
        ErrorKind::InvalidLink
    );
    // A version 0 CID: a bare SHA-256 multihash.
    let v0 = link_hex(&cid.as_bytes()[2..]);
    assert_eq!(validate(&v0).unwrap_err().kind, ErrorKind::InvalidLink);
    // One digest byte short, and one too many.
    let short = link_hex(&cid.as_bytes()[..35]);
    assert_eq!(validate(&short).unwrap_err().kind, ErrorKind::InvalidLink);
    let mut long = cid.as_bytes().to_vec();
    long.push(0);
    assert_eq!(
        validate(&link_hex(&long)).unwrap_err().kind,
        ErrorKind::InvalidLink
    );
}

#[test]
fn links_with_other_hashes_are_kept_but_are_not_cids() {
    // Version 1, DRISL content, SHA-512: well formed, but not the blessed form.
    let mut bytes = vec![0x01, 0x71, 0x13, 0x40];
    bytes.extend_from_slice(&[7u8; 64]);
    let encoded = link_hex(&bytes);
    let mut d = Decoder::new(&encoded);
    let link = d.link().unwrap();
    assert_eq!(link.as_bytes(), bytes.as_slice());
    assert!(link.to_cid().is_err());
    d.finish().unwrap();
    // The typed read that demands the blessed form refuses it.
    assert_eq!(
        Decoder::new(&encoded).cid().unwrap_err().kind,
        ErrorKind::InvalidLink
    );
    // It still round-trips through the owned value.
    let mut out = Vec::new();
    assert!(Value::decode(&encoded).unwrap().encode(&mut out));
    assert_eq!(out, encoded);
}

#[test]
fn nothing_before_or_after() {
    assert_eq!(kind(""), Err(ErrorKind::UnexpectedEnd));
    assert_eq!(kind("0000"), Err(ErrorKind::TrailingBytes));
    assert_eq!(kind("a000"), Err(ErrorKind::TrailingBytes));
    assert_eq!(kind("8100f6"), Err(ErrorKind::TrailingBytes));
    assert_eq!(kind("82"), Err(ErrorKind::UnexpectedEnd));
    assert_eq!(kind("8200"), Err(ErrorKind::UnexpectedEnd));
    assert_eq!(kind("a16161"), Err(ErrorKind::UnexpectedEnd));
}

#[test]
fn lengths_larger_than_the_input_fail_before_anything_is_reserved() {
    for h in [
        "9a00100000",
        "5a7fffffff",
        "7a7fffffff",
        "ba00100000",
        "bb7fffffffffffffff",
        "9b7fffffffffffffff",
    ] {
        assert_eq!(kind(h), Err(ErrorKind::UnexpectedEnd), "{h}");
    }
}

#[test]
fn depth_limit() {
    let nested = |levels: usize, inner: &str| format!("{}{inner}", "81".repeat(levels));
    // 32 levels of containers are fine, whether the innermost is empty or not.
    assert!(kind(&nested(32, "00")).is_ok());
    assert!(kind(&nested(31, "80")).is_ok());
    assert!(kind(&nested(31, "a0")).is_ok());
    // 33 are not.
    assert_eq!(kind(&nested(33, "00")), Err(ErrorKind::DepthExceeded));
    assert_eq!(kind(&nested(32, "80")), Err(ErrorKind::DepthExceeded));
    assert_eq!(kind(&nested(32, "a0")), Err(ErrorKind::DepthExceeded));
    // And decoding into an owned value stops at the same place.
    assert!(Value::decode(&hex(&nested(33, "00"))).is_err());
}

#[test]
fn typed_reads() {
    // {"k": h'01', "n": null, "t": [true, -5]}
    let buf = hex("a3616b4101616ef6617482f524");
    let mut d = Decoder::new(&buf);
    assert_eq!(d.map_len().unwrap(), 3);
    assert_eq!(d.text().unwrap(), "k");
    assert_eq!(d.bytes().unwrap(), &[1]);
    assert_eq!(d.text().unwrap(), "n");
    assert_eq!(d.cid_or_null().unwrap(), None);
    assert_eq!(d.text().unwrap(), "t");
    assert_eq!(d.array_len().unwrap(), 2);
    assert!(d.bool().unwrap());
    assert!(!d.is_done());
    assert_eq!(d.int().unwrap(), -5);
    assert!(d.is_done());
    d.finish().unwrap();

    // Asking for the wrong type is an error, not a coercion.
    assert_eq!(
        Decoder::new(&buf).array_len().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    assert_eq!(
        Decoder::new(&hex("01")).text().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    assert_eq!(
        Decoder::new(&hex("01")).cid_or_null().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    // Reading past the end, and finishing early.
    let one = hex("01");
    let mut d = Decoder::new(&one);
    d.int().unwrap();
    assert_eq!(d.next().unwrap_err().kind, ErrorKind::UnexpectedEnd);
    let buf2 = hex("820102");
    let mut d = Decoder::new(&buf2);
    d.array_len().unwrap();
    d.int().unwrap();
    assert_eq!(d.finish().unwrap_err().kind, ErrorKind::UnexpectedEnd);
}

#[test]
fn skip_returns_the_item_bytes() {
    // {"a": {"x": [1, 2]}, "b": 7}
    let buf = hex("a26161a1617882010261 6207".replace(' ', "").as_str());
    let mut d = Decoder::new(&buf);
    assert_eq!(d.map_len().unwrap(), 2);
    assert_eq!(d.text().unwrap(), "a");
    let inner = d.skip().unwrap();
    assert_eq!(inner, hex("a16178820102").as_slice());
    assert_eq!(d.text().unwrap(), "b");
    assert_eq!(d.skip().unwrap(), &[0x07]);
    d.finish().unwrap();
    // Skipped content is still checked.
    let bad = hex("a26161a2616201616102616207");
    let mut d = Decoder::new(&bad);
    d.map_len().unwrap();
    d.text().unwrap();
    assert_eq!(d.skip().unwrap_err().kind, ErrorKind::KeyOrder);
}

#[test]
fn encoder_writes_shortest_forms() {
    let mut out = Vec::new();
    let mut e = Encoder::new(&mut out);
    e.array(9);
    for v in [
        0,
        23,
        24,
        255,
        256,
        65_535,
        65_536,
        i64::from(u32::MAX),
        i64::from(u32::MAX) + 1,
    ] {
        e.int(v);
    }
    assert_eq!(
        out,
        hex(
            "89001718181 8ff19010019ffff1a000100001affffffff1b0000000100000000"
                .replace(' ', "")
                .as_str()
        )
    );
    let mut out = Vec::new();
    Encoder::new(&mut out)
        .array(4)
        .int(-1)
        .int(-24)
        .int(-25)
        .int(i64::MIN);
    assert_eq!(
        out,
        hex("842037 38183b7fffffffffffffff".replace(' ', "").as_str())
    );
    // Whatever the encoder writes, the strict decoder reads.
    let mut d = Decoder::new(&out);
    assert_eq!(d.next().unwrap(), Item::Array(4));
    assert_eq!(d.int().unwrap(), -1);
}

#[test]
fn an_invalid_link_leaves_the_output_untouched() {
    let mut out = vec![0xaa];
    assert!(!Value::Array(vec![Value::Int(1), Value::Link(vec![1, 2, 3])]).encode(&mut out));
    assert_eq!(out, vec![0xaa]);
}

#[test]
fn hashing_known_answers() {
    // SHA-256 of nothing and of "abc", from FIPS 180-2.
    assert_eq!(
        solarpds_drisl::sha256(b"").to_vec(),
        hex("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
    );
    assert_eq!(
        solarpds_drisl::sha256(b"abc").to_vec(),
        hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    let cid = Cid::of_drisl(b"abc");
    assert_eq!(cid.digest(), solarpds_drisl::sha256(b"abc").as_slice());
    assert_eq!(cid.codec(), solarpds_drisl::Codec::Drisl);
    assert_eq!(Cid::of_raw(b"abc").codec(), solarpds_drisl::Codec::Raw);
    assert_eq!(format!("{cid:?}"), cid.to_string());
}

#[test]
fn typed_reads_of_the_wrong_kind_fail() {
    let one = hex("01");
    assert_eq!(
        Decoder::new(&one).null().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    assert_eq!(
        Decoder::new(&one).bool().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    assert_eq!(
        Decoder::new(&one).bytes().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    assert_eq!(
        Decoder::new(&one).link().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    assert_eq!(
        Decoder::new(&one).map_len().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    let null = hex("f6");
    assert_eq!(
        Decoder::new(&null).int().unwrap_err().kind,
        ErrorKind::UnexpectedType
    );
    Decoder::new(&null).null().unwrap();

    // A link where a link or null is allowed.
    let cid = Cid::of_drisl(b"x");
    let link = link_hex(cid.as_bytes());
    assert_eq!(Decoder::new(&link).cid_or_null().unwrap(), Some(cid));
    assert_eq!(Decoder::new(&link).cid().unwrap(), cid);
    // A well-formed link that is not in the blessed form is not a CID.
    let mut other = vec![0x01, 0x71, 0x13, 0x40];
    other.extend_from_slice(&[7u8; 64]);
    let other = link_hex(&other);
    assert_eq!(
        Decoder::new(&other).cid_or_null().unwrap_err().kind,
        ErrorKind::InvalidLink
    );
}

#[test]
fn position_and_what_follows_the_end() {
    // [1, "ab"] then a stray byte.
    let buf = hex("8201626162ff");
    let mut d = Decoder::new(&buf);
    assert_eq!(d.position(), 0);
    d.array_len().unwrap();
    assert_eq!(d.position(), 1);
    d.int().unwrap();
    assert_eq!(d.position(), 2);
    assert_eq!(d.text().unwrap(), "ab");
    assert_eq!(d.position(), 5);
    assert!(d.is_done());
    // Reading on reports the stray byte, at its offset.
    let err = d.next().unwrap_err();
    assert_eq!((err.kind, err.offset), (ErrorKind::TrailingBytes, 5));
    assert_eq!(d.finish().unwrap_err().kind, ErrorKind::TrailingBytes);
}

#[test]
fn errors_say_where_and_what() {
    let err = validate(&hex("8201f97e00")).unwrap_err();
    assert_eq!((err.kind, err.offset), (ErrorKind::Float, 2));
    let text = err.to_string();
    assert!(text.contains("float") && text.contains("byte 2"), "{text}");
    for e in [
        solarpds_drisl::CidError::Length,
        solarpds_drisl::CidError::Version,
        solarpds_drisl::CidError::Codec,
        solarpds_drisl::CidError::HashType,
        solarpds_drisl::CidError::HashLength,
        solarpds_drisl::CidError::Encoding,
    ] {
        assert!(e.to_string().len() > 10, "{e:?}");
    }
}

#[test]
fn keys_compare_in_canonical_order_and_values_can_be_looked_up() {
    use solarpds_drisl::Key;
    // Shorter first, then by bytes: the order the encoding requires.
    assert!(Key::from("b") < Key::from("aa"));
    assert!(Key::from("aa") < Key::from("ab"));
    assert!(Key::from("ab") > Key::from("aa"));
    assert_eq!(
        Key::from("a").partial_cmp(&Key::from("a")),
        Some(std::cmp::Ordering::Equal)
    );

    // {"aa": 1, "b": [2]}
    let value = Value::decode(&hex("a2616281026261 6101".replace(' ', "").as_str())).unwrap();
    assert_eq!(value.get("aa"), Some(&Value::Int(1)));
    assert_eq!(value.get("b"), Some(&Value::Array(vec![Value::Int(2)])));
    assert_eq!(value.get("missing"), None);
    assert_eq!(Value::Int(1).get("aa"), None);
}
