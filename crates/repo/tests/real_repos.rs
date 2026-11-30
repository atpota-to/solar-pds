//! Checks that run over real repo exports, when there are any.
//!
//! The exports are not in the repo. Put `.car` files in `testdata/` at the
//! top of the repo (see `docs/core.md` for how to fetch one) and these tests
//! use them. With none there, as in CI, they pass without doing anything.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_drisl::{Cid, Value, to_json, validate};
use solarpds_mst::Node;
use solarpds_repo::{CarReader, Commit};
use solarpds_testkit::{b64, json_to_value};
use std::path::PathBuf;

fn exports() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "car"))
        .collect();
    files.sort();
    files
}

/// Rewrites the two shapes that atproto's JSON cannot tell apart from a link
/// or a byte string: a map whose only key is `$link` or `$bytes` and whose
/// value is text. In JSON those look exactly like the real thing, so reading
/// the JSON back gives a link or bytes where the record had a map.
///
/// Returns how many it rewrote.
fn as_json_would_read_it(value: &mut Value) -> u64 {
    match value {
        Value::Array(items) => items.iter_mut().map(as_json_would_read_it).sum(),
        Value::Map(map) => {
            let only = (map.len() == 1).then(|| map.iter().next()).flatten();
            let replacement = match only {
                Some((key, Value::Text(text))) if key.0 == "$link" => Cid::parse(text)
                    .ok()
                    .map(|cid| Value::Link(cid.as_bytes().to_vec())),
                Some((key, Value::Text(text))) if key.0 == "$bytes" => {
                    Some(Value::Bytes(b64(text)))
                }
                _ => None,
            };
            match replacement {
                Some(new) => {
                    *value = new;
                    1
                }
                None => map.values_mut().map(as_json_would_read_it).sum(),
            }
        }
        _ => 0,
    }
}

/// Every record in every export goes out as JSON, is read by a separate
/// parser, converted back, and must encode to the bytes it started as.
///
/// The one exception is a record that stores a link or bytes the way JSON
/// writes them, as a map. JSON cannot carry that distinction, for anyone.
/// Those records are counted, and must come back as exactly what a reader of
/// the JSON would understand.
#[test]
fn every_real_record_survives_the_trip_through_json() {
    let mut json = Vec::new();
    for path in exports() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let file = std::fs::read(&path).unwrap();
        let (mut records, mut skipped, mut ambiguous) = (0u64, 0u64, 0u64);
        for block in CarReader::new(&file).unwrap() {
            let (cid, bytes) = block.unwrap();
            // Tree nodes and the commit are not records, and blocks that are
            // not DRISL at all are not this test's business.
            if Node::decode(bytes).is_ok()
                || Commit::decode(bytes).is_ok()
                || validate(bytes).is_err()
            {
                skipped += 1;
                continue;
            }
            json.clear();
            to_json(bytes, &mut json).unwrap();
            let parsed: serde_json::Value = serde_json::from_slice(&json)
                .unwrap_or_else(|e| panic!("{name}: {cid}: not valid JSON: {e}"));
            let back = json_to_value(&parsed).unwrap_or_else(|e| panic!("{name}: {cid}: {e}"));

            let mut expected = Value::decode(bytes).unwrap();
            let rewritten = as_json_would_read_it(&mut expected);
            assert_eq!(
                back, expected,
                "{name}: {cid}: changed on the way through JSON"
            );
            if rewritten == 0 {
                let mut again = Vec::new();
                assert!(back.encode(&mut again));
                assert_eq!(again, bytes, "{name}: {cid}");
            } else {
                ambiguous += 1;
            }
            records += 1;
        }
        println!(
            "{name}: {records} records through JSON and back, {ambiguous} of them holding a map that JSON reads as a link or bytes; {skipped} other blocks"
        );
    }
}

/// What real records look like against the rules an import applies to each
/// one. Prints the counts, and fails if a record that an import would refuse
/// turns up, so that tightening those rules is a decision and not a surprise.
#[test]
fn every_real_record_is_one_an_import_accepts() {
    use solarpds_mst::{MemoryStore, Visit, WalkOptions, walk};
    use solarpds_repo::record_type;
    for path in exports() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let file = std::fs::read(&path).unwrap();
        let reader = CarReader::new(&file).unwrap();
        let root = reader.roots()[0];
        let mut blocks = MemoryStore::new();
        for block in reader {
            let (cid, bytes) = block.unwrap();
            blocks.put(cid, bytes.to_vec());
        }
        let commit = Commit::decode(blocks.bytes(&root).unwrap()).unwrap();
        let mut leaves = Vec::new();
        walk(&mut blocks, &commit.data, WalkOptions::default(), |v| {
            if let Visit::Leaf { key, value } = v {
                leaves.push((String::from_utf8(key.to_vec()).unwrap(), *value));
            }
            true
        })
        .unwrap();
        let (mut ok, mut other_type, mut no_type, mut refused, mut raw_named) =
            (0u64, 0u64, 0u64, 0u64, 0u64);
        for (path, cid) in &leaves {
            let collection = path.split_once('/').unwrap().0;
            if cid.codec() != solarpds_drisl::Codec::Drisl {
                raw_named += 1;
            }
            match record_type(blocks.bytes(cid).unwrap()) {
                Ok(Some(t)) if t == collection => ok += 1,
                Ok(Some(_)) => other_type += 1,
                Ok(None) => no_type += 1,
                Err(e) => {
                    refused += 1;
                    println!("{name}: {path}: {e}");
                }
            }
        }
        println!(
            "{name}: {ok} records whose $type is their collection, {other_type} with another $type, {no_type} with none, {refused} refused, {raw_named} named by a raw link"
        );
        assert_eq!(refused, 0, "{name}");
    }
}
