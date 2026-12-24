//! Archives, held to what the reference and the interop fixtures of the format
//! say of each, however they are fed and however they are damaged.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{Rng, damage, hex, unhex, vectors};
use solarpds_space::star::{self, Item, LIMITS, Limits, Reader, StarError};
use solarpds_space::{Commit, CommitError, SetHash};

/// Everything in an archive, in order.
#[derive(Debug, Default, PartialEq, Eq)]
struct Whole {
    meta: Vec<u8>,
    pairs: Vec<(Vec<u8>, Vec<u8>)>,
}

/// Reads an archive that comes in pieces.
fn read<'p>(
    mut reader: Reader,
    pieces: impl IntoIterator<Item = &'p [u8]>,
) -> Result<Whole, StarError> {
    let (mut whole, mut ended) = (Whole::default(), false);
    for piece in pieces {
        reader.feed(piece);
        while let Some(item) = reader.next()? {
            assert!(!ended, "something came after the end");
            match item {
                Item::Meta(meta) => {
                    assert!(whole.meta.is_empty() && whole.pairs.is_empty());
                    whole.meta = meta.to_vec();
                }
                Item::Pair { key, value } => whole.pairs.push((key.to_vec(), value.to_vec())),
                Item::End => ended = true,
            }
        }
    }
    reader.finish()?;
    assert!(ended);
    Ok(whole)
}

/// The same bytes in pieces of a size that is another each time.
fn pieces<'b>(rng: &mut Rng, mut bytes: &'b [u8]) -> Vec<&'b [u8]> {
    let most = [1, 3, 20, 200, 100_000][rng.index(5)];
    let mut all = Vec::new();
    while !bytes.is_empty() {
        let (piece, rest) = bytes.split_at((1 + rng.index(most)).min(bytes.len()));
        all.push(piece);
        // Nothing at all may come, too.
        if rng.chance(1, 8) {
            all.push(&[]);
        }
        bytes = rest;
    }
    all
}

/// Writes an archive again.
fn written(whole: &Whole) -> Vec<u8> {
    let mut out = Vec::new();
    star::head(&whole.meta, &mut out);
    for (key, value) in &whole.pairs {
        star::pair(key, value, &mut out);
    }
    star::end(&mut out);
    out
}

/// What the reference's words for a refusal are here.
fn named(message: &str) -> StarError {
    if message == "unexpected end of archive" {
        StarError::CutShort
    } else if message.starts_with("length ") {
        StarError::TooLarge
    } else {
        StarError::Malformed
    }
}

#[test]
fn the_format_is_read_as_the_fixtures_and_the_reference_have_it() {
    let (mut good, mut refused) = (0, 0);
    let mut rng = Rng::new(1);
    for case in vectors("star.json")["framing"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let bytes = unhex(case["hex"].as_str().unwrap());
        let limit = |name| {
            case["limits"][name]
                .as_u64()
                .map_or(usize::MAX, |n| n as usize)
        };
        let limits = Limits {
            meta: limit("maxMetaLength"),
            key: limit("maxKeyLength"),
            value: limit("maxValueLength"),
        };
        let ours = read(Reader::in_any_order(limits), [&bytes[..]]);
        for _ in 0..20 {
            let pieces = pieces(&mut rng, &bytes);
            assert_eq!(read(Reader::in_any_order(limits), pieces), ours, "{name}");
        }
        if case["accepted"] == true {
            let ours = ours.unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(hex(&ours.meta), case["value"]["meta"], "{name}");
            let pairs = case["value"]["pairs"].as_array().unwrap();
            assert_eq!(ours.pairs.len(), pairs.len(), "{name}");
            for ((key, value), theirs) in ours.pairs.iter().zip(pairs) {
                assert_eq!((hex(key), hex(value)), pair_of(theirs), "{name}");
            }
            assert_eq!(written(&ours), bytes, "{name}");
            good += 1;
        } else {
            let want = if name.ends_with("(empty)") || name.ends_with("truncated magic") {
                // As far as it goes it is right.
                StarError::CutShort
            } else if usize::BITS < 64 && name.contains("2^56") {
                // More than there can ever be on a 32-bit processor, and refused at
                // once there. Where there is a limit, as there is in the server, it
                // is refused at once by any.
                StarError::TooLarge
            } else {
                named(case["message"].as_str().unwrap())
            };
            assert_eq!(ours, Err(want), "{name}");
            refused += 1;
        }
    }
    assert_eq!((good, refused), (21, 41));
}

fn pair_of(pair: &serde_json::Value) -> (String, String) {
    let text = |n: usize| pair[n].as_str().unwrap().to_owned();
    (text(0), text(1))
}

/// Why the archive of a repo is refused.
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    Star(StarError),
    Commit(CommitError),
    /// The records do not come to what the commit says.
    Data,
}

/// Reads the archive of a repo as whoever takes one in has to: to its paths and
/// CIDs, once the set hash is what the commit says.
fn repo(bytes: &[u8], size: usize) -> Result<Vec<(String, String)>, Refused> {
    let whole = read(Reader::new(LIMITS), bytes.chunks(size)).map_err(Refused::Star)?;
    let commit = Commit::from_star_meta(&whole.meta).map_err(Refused::Commit)?;
    let (mut set, mut records) = (SetHash::empty(), Vec::new());
    for (key, value) in &whole.pairs {
        let (path, cid) = star::record(key, value).map_err(Refused::Star)?;
        set.add(path.as_str(), &cid).unwrap();
        records.push((path.to_string(), cid.to_string()));
    }
    if set.data() != commit.data {
        return Err(Refused::Data);
    }
    assert_eq!(written(&whole), bytes);
    Ok(records)
}

/// The archive of a case, which is made again if it is too long to be written
/// out.
fn archive(case: &serde_json::Value, meta: &[u8], record: &[u8]) -> Vec<u8> {
    if let Some(whole) = case["hex"].as_str() {
        return unhex(whole);
    }
    let name = case["name"].as_str().unwrap();
    let start = unhex(case["hex_start"].as_str().unwrap());
    let path = |len: usize| {
        let start = "com.example.post/";
        format!("{start}{}", "a".repeat(len - start.len())).into_bytes()
    };
    // {"a": as many zeros as make it this long}
    let large = |len: usize| {
        let mut value = b"\xa1\x61a\x5a".to_vec();
        value.extend_from_slice(&(len as u32 - 8).to_be_bytes());
        value.resize(len, 0);
        value
    };
    let mut out = Vec::new();
    let (key, value) = match name {
        "metadata of over 65,536 bytes" => {
            // One more field in front, of 65,536 characters.
            let mut long = b"\xa7\x61x\x7a\x00\x01\x00\x00".to_vec();
            long.resize(long.len() + 65_536, b'x');
            long.extend_from_slice(&meta[1..]);
            star::head(&long, &mut out);
            star::end(&mut out);
            assert_eq!(out.len(), case["length"]);
            assert_eq!(out[..64], start, "{name}");
            return out;
        }
        "key at 4096 bytes is over what an NSID and rkey can be" => (path(4096), record.to_vec()),
        "key at 4097 bytes" => (path(4097), record.to_vec()),
        "record of 1,048,576 bytes" => (path(18), large(1_048_576)),
        "record of 1,048,577 bytes" => (path(18), large(1_048_577)),
        other => panic!("no way to make {other}"),
    };
    star::head(meta, &mut out);
    star::pair(&key, &value, &mut out);
    star::end(&mut out);
    assert_eq!(out.len(), case["length"], "{name}");
    // The digest goes over the end of what is given of it.
    out[37..64].copy_from_slice(&start[37..]);
    assert_eq!(out[..64], start, "{name}");
    if let Some(data) = case["value"]["commit"]["data"].as_str() {
        out[37..69].copy_from_slice(&unhex(data));
    }
    out
}

/// What the reference's own reader takes and this refuses. Its PDS refuses most
/// of them later on, when it writes the records again.
const STRICTER: [(&str, Refused); 11] = [
    // A space's name has no fragment.
    (
        "space has a fragment",
        Refused::Commit(CommitError::Field("space")),
    ),
    // It loses the mark, and takes what is left.
    (
        "key starts with a byte order mark",
        Refused::Star(StarError::NotARecord),
    ),
    // Not written in the one way there is.
    (
        "map keys not in order (b, a)",
        Refused::Star(StarError::NotARecord),
    ),
    (
        "map keys in plain byte order, longer first (aa, b)",
        Refused::Star(StarError::NotARecord),
    ),
    // Not in atproto's data model.
    (
        "a float 1.5 in 64 bits",
        Refused::Star(StarError::NotARecord),
    ),
    (
        "a float 1.0 in 64 bits",
        Refused::Star(StarError::NotARecord),
    ),
    ("a float in 16 bits", Refused::Star(StarError::NotARecord)),
    ("undefined", Refused::Star(StarError::NotARecord)),
    (
        "text that is not UTF-8",
        Refused::Star(StarError::NotARecord),
    ),
    // Deeper than anything here goes.
    ("nested 40 deep", Refused::Star(StarError::TooDeep)),
    ("nested 300 deep", Refused::Star(StarError::TooDeep)),
];

#[test]
fn a_repos_archive_is_judged_as_the_reference_judges_it() {
    let file = vectors("star.json");
    let cases = file["repos"].as_array().unwrap();
    let bytes = |name: &str| {
        let case = cases.iter().find(|case| case["name"] == name).unwrap();
        unhex(case["hex"].as_str().unwrap())
    };
    let plain = read(Reader::new(LIMITS), [&bytes("two records")[..]]).unwrap();
    let (mut good, mut refused, mut stricter) = (0, 0, 0);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let bytes = archive(case, &plain.meta, &plain.pairs[0].1);
        let ours = repo(&bytes, 65_536);
        assert_eq!(repo(&bytes, 7), ours, "{name}");
        if case["accepted"] == true {
            if let Some((_, want)) = STRICTER.iter().find(|(n, _)| *n == name) {
                assert_eq!(ours.as_ref(), Err(want), "{name}");
                stricter += 1;
                continue;
            }
            let ours = ours.unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let theirs = case["value"]["records"].as_array().unwrap();
            assert_eq!(ours.len(), theirs.len(), "{name}");
            for ((path, cid), theirs) in ours.iter().zip(theirs) {
                let text = |name: &str| theirs[name].as_str().unwrap();
                assert_eq!(*path, format!("{}/{}", text("collection"), text("rkey")));
                assert_eq!(cid, text("cid"), "{name}");
            }
            good += 1;
            continue;
        }
        let ours = ours.expect_err(name);
        let message = case["message"].as_str().unwrap();
        let of = |starts: &[&str]| starts.iter().any(|start| message.starts_with(start));
        let as_theirs = match ours {
            // The digest is known to be too short as soon as it is read.
            Refused::Commit(CommitError::Field("data")) if name == "data of 31 bytes" => true,
            Refused::Commit(_) => of(&["invalid repo metadata", "unsupported commit version"]),
            Refused::Data => of(&["records do not match the commit data"]),
            Refused::Star(StarError::NotARecord) => of(&["invalid record", "invalid NSID in"]),
            Refused::Star(StarError::OutOfOrder) => of(&["records out of order"]),
            Refused::Star(e) => case["error"] == "StarParseError" && e == named(message),
        };
        assert!(as_theirs, "{name}: {ours:?} for {message}");
        refused += 1;
    }
    assert_eq!((good, refused, stricter), (11, 42, 11));
}

#[test]
fn an_archive_cut_short_anywhere_is_never_taken_for_whole() {
    let file = vectors("star.json");
    let whole = file["repos"].as_array().unwrap();
    let whole = whole.iter().find(|c| c["name"] == "two records").unwrap();
    let whole = unhex(whole["hex"].as_str().unwrap());
    for len in 0..whole.len() {
        let cut = read(Reader::new(LIMITS), whole[..len].chunks(50));
        assert_eq!(cut, Err(StarError::CutShort), "{len}");
    }
    assert!(read(Reader::new(LIMITS), whole.chunks(50)).is_ok());
    for more in [0, 1, 0x2a] {
        let longer = [&whole[..], &[more]].concat();
        for size in [1, longer.len()] {
            let read = read(Reader::new(LIMITS), longer.chunks(size));
            assert_eq!(read, Err(StarError::Malformed), "{more}");
        }
    }
}

/// However an archive is damaged, what comes of it does not depend on how it is
/// fed, and what is taken is written again to the byte.
#[test]
fn a_damaged_archive_is_refused_or_is_another_good_one() {
    let file = vectors("star.json");
    let mut whole = Vec::new();
    for profile in ["repos", "space_metas"] {
        for case in file[profile].as_array().unwrap() {
            if case["accepted"] == true && case["hex"].as_str().is_some_and(|h| h.len() < 2_000) {
                whole.push(unhex(case["hex"].as_str().unwrap()));
            }
        }
    }
    let mut rng = Rng::new(3);
    let (mut good, mut refused) = (0, 0);
    for _ in 0..40_000 {
        let from = &whole[rng.index(whole.len())];
        let bytes = damage(
            &mut rng,
            from,
            &[0, 1, 2, 0x2a, 0x6c, 0x7f, 0x80, 0x81, 0xff],
        );
        let ours = read(Reader::new(LIMITS), [&bytes[..]]);
        let pieces = pieces(&mut rng, &bytes);
        assert_eq!(read(Reader::new(LIMITS), pieces), ours, "{}", hex(&bytes));
        if let Ok(ours) = ours {
            assert_eq!(written(&ours), bytes);
            assert!(ours.pairs.is_sorted_by(|a, b| a.0 < b.0));
            for (key, value) in &ours.pairs {
                let _ = star::record(key, value);
            }
            let _ = Commit::from_star_meta(&ours.meta);
            good += 1;
        } else {
            refused += 1;
        }
    }
    assert!(good > 1_000 && refused > 1_000, "{good} {refused}");
}
