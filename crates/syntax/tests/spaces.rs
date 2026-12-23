//! The names of spaces and of records in them, held to what the reference
//! makes of each one in `tests/vectors/spaces/uris.json`.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use serde_json::Value;
use solarpds_syntax::{
    Did, MAX_SPACE_REF_LEN, Nsid, RecordKey, SpaceRef, SyntaxError, Tid, space_record_uri,
};

const AUTHORITY: &str = "did:plc:ewvi7nxzyoun6zhxrhs64oiz";
const REPO: &str = "did:plc:aaaabbbbccccddddeeeeffff";

fn cases(section: &str) -> Vec<Value> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/vectors/spaces/");
    let text = std::fs::read_to_string(format!("{path}{}", "uris.json")).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    file[section].as_array().unwrap().clone()
}

/// The longest DID, and one byte more if `more` is 1.
fn long_did(more: usize) -> String {
    format!("did:web:{}", "a".repeat(2040 + more))
}

/// The longest NSID, and one byte more if `more` is 1.
fn long_nsid(more: usize) -> String {
    format!("{}bb.{}", "a.".repeat(126), "c".repeat(62 + more))
}

/// A case's text. The file has only the start and the length of a long one.
fn text(case: &Value) -> String {
    if let Some(text) = case["text"].as_str() {
        return text.to_owned();
    }
    let start = case["start"].as_str().unwrap();
    let space = format!("at:space/{AUTHORITY}/com.example.group");
    let whole = match case["name"].as_str() {
        Some("skey of 512") => format!("{space}/{}", "k".repeat(512)),
        Some("skey of 513") => format!("{space}/{}", "k".repeat(513)),
        Some("authority of 2048") => format!("at:space/{}/com.example.group/x", long_did(0)),
        Some("authority of 2049") => format!("at:space/{}/com.example.group/x", long_did(1)),
        Some("rkey of 513") => {
            let rkey = "r".repeat(513);
            format!("{space}/3kbcq3p7ad400/{REPO}/com.example.post/{rkey}")
        }
        Some("longest") => {
            let (did, nsid, key) = (long_did(0), long_nsid(0), "k".repeat(512));
            format!("at:space/{did}/{nsid}/{key}/{did}/{nsid}/{key}")
        }
        Some(other) => panic!("no way to make {other}"),
        None => {
            // One part, which goes on as it starts.
            let len = usize::try_from(case["length"].as_u64().unwrap()).unwrap();
            match case["kind"].as_str().unwrap() {
                "did" => long_did(len - 2048),
                "nsid" => long_nsid(len - 317),
                _ => "x".repeat(len),
            }
        }
    };
    assert_eq!(whole.len() as u64, case["length"].as_u64().unwrap());
    assert!(whole.starts_with(start), "{start}");
    whole
}

#[test]
fn a_reference_to_a_space_is_good_where_the_reference_says_so() {
    let mut good = 0;
    for case in cases("refs") {
        let (name, text) = (&case["name"], text(&case));
        let ours = SpaceRef::new(&text);
        assert_eq!(ours.is_ok(), case["accepted"], "{name}: {ours:?}");
        let Ok(space) = ours else { continue };
        good += 1;
        let want = &case["value"];
        assert_eq!(space.authority().as_str(), want["did"], "{name}");
        assert_eq!(space.kind().as_str(), want["type"], "{name}");
        assert_eq!(space.skey().as_str(), want["skey"], "{name}");
        // It is its own normal form.
        assert_eq!(space.to_string(), text, "{name}");
        assert_eq!(want["text"].as_str().unwrap_or(&text), text, "{name}");
    }
    assert_eq!((good, cases("refs").len()), (9, 39));
}

#[test]
fn the_name_of_a_record_in_a_space_is_good_where_the_reference_says_so() {
    let mut good = Vec::new();
    for case in cases("uris") {
        let (name, text) = (case["name"].as_str().unwrap(), text(&case));
        let ours = space_record_uri(&text);
        let want = match name {
            // These are URIs too, but one is not of a record, and a fragment is
            // no part of a record's name.
            "a space" | "a fragment" => {
                assert_eq!(case["is_space_at_uri"], true, "{name}");
                false
            }
            _ => case["is_space_at_uri"] == true,
        };
        assert_eq!(ours.is_some(), want, "{name}");
        if let Some((space, repo, path)) = ours {
            assert_eq!(format!("{space}/{repo}/{path}"), text, "{name}");
            good.push(name.to_owned());
        }
    }
    assert_eq!(good, ["a record", "longest"]);
}

#[test]
fn each_part_is_good_where_the_reference_says_so() {
    let parts = cases("parts");
    assert_eq!(parts.len(), 73);
    for case in parts {
        let text = text(&case);
        let ok = match case["kind"].as_str().unwrap() {
            "did" => Did::new(&text).is_ok(),
            "nsid" => Nsid::new(&text).is_ok(),
            "record-key" => RecordKey::new(&text).is_ok(),
            "tid" => Tid::parse(&text).is_ok(),
            other => panic!("no such part: {other}"),
        };
        assert_eq!(ok, case["accepted"], "{} {text:?}", case["kind"]);
    }
}

#[test]
fn the_longest_reference_is_as_long_as_it_says() {
    let longest = format!(
        "at:space/{}/{}/{}",
        long_did(0),
        long_nsid(0),
        "k".repeat(512)
    );
    assert!(SpaceRef::new(&longest).is_ok());
    assert_eq!(longest.len(), MAX_SPACE_REF_LEN);
    assert_eq!(MAX_SPACE_REF_LEN, 2888);
}

#[test]
fn what_is_wrong_is_said() {
    let refused = |text| SpaceRef::new(text).unwrap_err();
    // Not a reference to a space at all.
    for text in [
        "",
        "at:space",
        "at:space/",
        "at://did:plc:a/com.example.group/a",
    ] {
        assert_eq!(refused(text), SyntaxError::InvalidStructure, "{text}");
    }
    assert_eq!(
        refused("at:space/did:plc:a/com.example.group/"),
        SyntaxError::Empty
    );
    // The name of a record in one.
    assert_eq!(
        refused("at:space/did:plc:a/com.example.group/a/did:plc:b/com.example.post/c"),
        SyntaxError::InvalidCharacter
    );
}

/// Cuts at every place, and every byte changed: whatever still reads is a name
/// written in its one way.
#[test]
fn a_damaged_name_is_refused_or_is_another_name() {
    let whole = format!("at:space/{AUTHORITY}/com.example.group/a/{REPO}/com.example.post/b");
    let hold = |text: &str| {
        if let Ok(space) = SpaceRef::new(text) {
            let (authority, kind, skey) = (space.authority(), space.kind(), space.skey());
            assert_eq!(format!("at:space/{authority}/{kind}/{skey}"), text);
            assert_eq!(space_record_uri(text), None);
        }
        if let Some((space, repo, path)) = space_record_uri(text) {
            assert_eq!(format!("{space}/{repo}/{path}"), text);
        }
    };
    for at in 0..=whole.len() {
        hold(&whole[..at]);
        hold(&whole[at..]);
        for new in [
            "/",
            "//",
            ":",
            ".",
            "%",
            "#",
            "?",
            " ",
            "\0",
            "\u{e9}",
            "\u{1f600}",
            "",
        ] {
            for end in [at, (at + 1).min(whole.len())] {
                hold(&format!("{}{new}{}", &whole[..at], &whole[end..]));
            }
        }
    }
}
