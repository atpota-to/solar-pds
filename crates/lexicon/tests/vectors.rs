//! The official vectors: the string formats, and records valid and invalid
//! against the catalog's example lexicon.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_lexicon::{Catalog, Checked, formats};

const VECTORS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/vectors/atproto-interop-tests"
);

fn lines(file: &str) -> Vec<String> {
    std::fs::read_to_string(format!("{VECTORS}/{file}"))
        .unwrap()
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn agree(check: fn(&str) -> bool, valid: &str, invalid: &[&str], except: &[&str]) {
    for s in lines(valid) {
        if !except.contains(&s.as_str()) {
            assert!(check(&s), "{valid}: refused {s:?}");
        }
    }
    for file in invalid {
        for s in lines(file) {
            if !except.contains(&s.as_str()) {
                assert!(!check(&s), "{file}: took {s:?}");
            }
        }
    }
}

#[test]
fn datetimes() {
    agree(
        formats::datetime,
        "syntax/datetime_syntax_valid.txt",
        &[
            "syntax/datetime_syntax_invalid.txt",
            "syntax/datetime_parse_invalid.txt",
        ],
        &[],
    );
}

#[test]
fn a_language_tag_has_no_variant_twice_wherever_they_stand() {
    // Whatever their case, and not only one after the other.
    for tag in [
        "de-1996-1996",
        "de-1996-1901-1996",
        "sl-rozaj-biske-1994-ROZAJ",
        "sl-ROZAJ-biske-rozaj",
    ] {
        assert!(!formats::language(tag), "{tag}");
    }
    // One that begins like another is not the other.
    for tag in [
        "de-1996-19960",
        "de-19960-1996",
        "sl-rozaj-biske-1994",
        "en-abcdefgh-abcdefg-abcdef-abcde",
    ] {
        assert!(formats::language(tag), "{tag}");
    }
}

#[test]
fn language_tags() {
    agree(
        formats::language,
        "syntax/language_syntax_valid.txt",
        &[
            "syntax/language_syntax_invalid.txt",
            "syntax/language_parse_invalid.txt",
        ],
        &[],
    );
}

#[test]
fn uris() {
    agree(
        formats::uri,
        "syntax/uri_syntax_valid.txt",
        &["syntax/uri_syntax_invalid.txt"],
        &[],
    );
    agree(
        formats::at_uri,
        "syntax/aturi_syntax_valid.txt",
        &["syntax/aturi_syntax_invalid.txt"],
        &[],
    );
}

#[test]
fn cid_strings() {
    // The reference's record validation takes a CID string only in its own
    // form, lowercase base32; the vectors also take other bases. This does
    // as the reference does, which the AppView is built on.
    agree(
        formats::cid,
        "syntax/cid_syntax_valid.txt",
        &["syntax/cid_syntax_invalid.txt"],
        &[
            "zdj7WWeQ43G6JJvLWQWZpyHuAMq6uYWRjkBXFad11vE2LHhQ7",
            "mBcDxtdWx0aWhhc2g+",
            "z7x3CtScH765HvShXT",
            "zdj7WhuEjrB52m1BisYCtmjH1hSKa7yZ3jEZ9JcXaFRD51wVz",
            "7134036155352661643226414134664076",
            "f017012202c5f688262e0ece8569aa6f94d60aad55ca8d9d83734e4a7430d0cff6588ec2b",
        ],
    );
    for other in [
        "zdj7WWeQ43G6JJvLWQWZpyHuAMq6uYWRjkBXFad11vE2LHhQ7",
        "mBcDxtdWx0aWhhc2g+",
    ] {
        assert!(!formats::cid(other));
    }
}

fn catalog() -> Catalog {
    let mut catalog = Catalog::default();
    catalog
        .add_json(&std::fs::read(format!("{VECTORS}/{}", "lexicon/catalog/record.json")).unwrap())
        .unwrap();
    catalog
}

fn records(file: &str) -> Vec<(String, String, solarpds_drisl::Value)> {
    let cases: serde_json::Value =
        serde_json::from_slice(&std::fs::read(format!("{VECTORS}/{file}")).unwrap()).unwrap();
    cases
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| {
            let mut data = c["data"].clone();
            // `{"$bytes": "123"}`, in two cases, is not canonical base64: its
            // last character carries bits that are not zero, and the data
            // model refuses it before any lexicon is asked. The bytes are only
            // there to be bytes, so the same field is given canonical ones.
            for field in ["bytes", "unknown"] {
                if data[field]["$bytes"] == "123" {
                    data[field]["$bytes"] = serde_json::json!("1234");
                }
            }
            let bytes = serde_json::to_vec(&data).unwrap();
            // Anything else the data model refuses never reaches a lexicon.
            let value = solarpds_drisl::from_json(&bytes).ok()?;
            Some((
                c["name"].as_str().unwrap().to_owned(),
                c["rkey"].as_str().unwrap().to_owned(),
                value,
            ))
        })
        .collect()
}

#[test]
fn records_valid_and_invalid() {
    let catalog = catalog();
    for (name, rkey, data) in records("lexicon/record-data-valid.json") {
        assert_eq!(
            catalog.validate_record("example.lexicon.record", &rkey, &data),
            Ok(Checked::Valid),
            "{name}"
        );
    }
    assert_eq!(records("lexicon/record-data-valid.json").len(), 3);
    // Every invalid case reaches a lexicon, none refused by the data model
    // first, and every one is refused there.
    let invalid = records("lexicon/record-data-invalid.json");
    assert_eq!(invalid.len(), 50);
    for (name, rkey, data) in invalid {
        if let Ok(found) = catalog.validate_record("example.lexicon.record", &rkey, &data) {
            panic!("{name}: taken, {found:?}");
        }
    }
}

#[test]
fn the_builtin_catalog() {
    let catalog = solarpds_lexicon::builtin();
    let types = catalog.record_types();
    assert!(types.contains(&"app.bsky.feed.post"), "{types:?}");
    assert_eq!(types.len(), 24);
    assert!(types.contains(&"com.germnetwork.declaration"), "{types:?}");
    let post = |text: &str| {
        solarpds_drisl::from_json(
            serde_json::json!({"$type": "app.bsky.feed.post", "text": text, "createdAt": "2026-12-01T00:00:00.000Z"})
                .to_string()
                .as_bytes(),
        )
        .unwrap()
    };
    assert_eq!(
        catalog.validate_record("app.bsky.feed.post", "3kaaaaaaaaaa2", &post("hi")),
        Ok(Checked::Valid)
    );
    // 300 graphemes at most: a family emoji is one, though it is five code
    // points and eighteen bytes. 150 of them are 750 code points, and fit.
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    assert_eq!(
        catalog.validate_record(
            "app.bsky.feed.post",
            "3kaaaaaaaaaa2",
            &post(&family.repeat(150))
        ),
        Ok(Checked::Valid)
    );
    assert!(
        catalog
            .validate_record(
                "app.bsky.feed.post",
                "3kaaaaaaaaaa2",
                &post(&"a".repeat(301))
            )
            .is_err()
    );
    assert!(
        catalog
            .validate_record("app.bsky.feed.post", "self", &post("hi"))
            .is_err()
    );
    assert_eq!(
        catalog.validate_record("com.example.thing", "x", &post("hi")),
        Ok(Checked::Unknown)
    );
}
