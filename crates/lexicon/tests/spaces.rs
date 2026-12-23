//! The string formats that have to do with spaces, held to what the
//! reference's record validation lets through.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use serde_json::Value;
use solarpds_lexicon::formats;

fn cases(section: &str) -> Vec<Value> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/vectors/spaces/");
    let text = std::fs::read_to_string(format!("{path}{}", "uris.json")).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    file[section].as_array().unwrap().clone()
}

/// The cases that are written out. The rest are about lengths, which
/// `solarpds_syntax` is held to.
fn written(section: &str) -> impl Iterator<Item = (String, String, Value)> {
    cases(section).into_iter().filter_map(|case| {
        let text = case["text"].as_str()?.to_owned();
        Some((case["name"].as_str()?.to_owned(), text, case))
    })
}

#[test]
fn an_at_uri_may_name_a_space_or_a_record_in_one() {
    let mut good = Vec::new();
    for (name, text, case) in written("uris") {
        let ok = formats::check("at-uri", &text);
        assert_eq!(ok, case["lexicon_format_at_uri"], "{name}: {text}");
        if ok {
            good.push(name);
        }
    }
    assert_eq!(good, ["a record", "a space", "a fragment"]);
}

#[test]
fn a_space_ref_is_what_the_reference_lets_through_but_for_a_fragment() {
    let mut stricter = Vec::new();
    for (name, text, case) in written("refs") {
        let ok = formats::check("space-ref", &text);
        if ok != case["lexicon_format_space_ref"] {
            assert!(!ok, "{name}: {text}");
            stricter.push(name);
        }
    }
    // It names a part of something, and no method of the reference takes it.
    assert_eq!(stricter, ["a JSON pointer fragment"]);
}
