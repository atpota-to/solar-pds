//! The data model's rules for what a client writes, and finding the blobs a
//! record refers to.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::{Cid, Value, from_json};
use solarpds_repo::{BlobRef, DataError, blob_refs, check_data, subject_of};
use solarpds_testkit::read_json_vector;

/// Reads JSON and applies the data model's rules, as the server does with
/// what a client sends.
fn accept(json: &str) -> Result<Value, String> {
    let value = from_json(json.as_bytes()).map_err(|e| e.to_string())?;
    check_data(&value).map_err(|e| e.to_string())?;
    Ok(value)
}

#[test]
fn the_official_vectors() {
    let valid = read_json_vector("data-model/data-model-valid.json");
    for case in valid.as_array().unwrap() {
        let json = serde_json::to_string(&case["json"]).unwrap();
        accept(&json).unwrap_or_else(|e| panic!("{}: {e}", case["note"]));
    }
    let invalid = read_json_vector("data-model/data-model-invalid.json");
    let invalid = invalid.as_array().unwrap();
    assert_eq!(invalid.len(), 12);
    for case in invalid {
        let json = serde_json::to_string(&case["json"]).unwrap();
        assert!(accept(&json).is_err(), "{} was accepted", case["note"]);
    }
}

#[test]
fn what_a_client_may_write() {
    let blob = r#"{"$type":"blob","ref":{"$link":"bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity"},"mimeType":"image/jpeg","size":10000}"#;
    for json in [
        r#"{}"#.to_owned(),
        r#"{"$type":"app.bsky.feed.post","text":"hi"}"#.to_owned(),
        format!(r#"{{"$type":"x.y.z","embed":{{"images":[{{"image":{blob}}}]}}}}"#),
        r#"{"a":[{"$type":"x.y.z#nested"}]}"#.to_owned(),
    ] {
        accept(&json).unwrap_or_else(|e| panic!("{json}: {e}"));
    }
    let check = |json: &str| check_data(&from_json(json.as_bytes()).unwrap());
    assert_eq!(check("[]"), Err(DataError::NotAMap));
    assert_eq!(check("1"), Err(DataError::NotAMap));
    assert_eq!(check(r#"{"a":{"$type":""}}"#), Err(DataError::BadType));
    assert_eq!(check(r#"{"a":[{"$type":7}]}"#), Err(DataError::BadType));
    // A blob with a field missing, one too many, or one of the wrong kind.
    let missing = blob.replace(r#","size":10000"#, "");
    let extra = blob.replace(r#""size":10000"#, r#""size":10000,"alt":"x""#);
    let text_size = blob.replace("10000", "\"10000\"");
    let text_ref = blob.replace(
        r#"{"$link":"bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity"}"#,
        r#""bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity""#,
    );
    for bad in [missing, extra, text_size, text_ref] {
        assert_eq!(
            check(&format!(r#"{{"x":{bad}}}"#)),
            Err(DataError::BadBlob),
            "{bad}"
        );
    }
}

fn drisl(json: &str) -> Vec<u8> {
    let mut out = Vec::new();
    assert!(from_json(json.as_bytes()).unwrap().encode(&mut out));
    out
}

#[test]
fn blobs_a_record_refers_to() {
    let a = "bafkreiccldh766hwcnuxnf2wh6jgzepf2nlu2lvcllt63eww5p6chi4ity";
    let b = Cid::of_raw(b"another").to_string();
    let record = format!(
        r#"{{"$type":"app.bsky.feed.post","embed":{{"$type":"app.bsky.embed.images","images":[
            {{"alt":"one","image":{{"$type":"blob","ref":{{"$link":"{a}"}},"mimeType":"image/jpeg","size":10}}}},
            {{"alt":"two","image":{{"cid":"{b}","mimeType":"image/png"}}}},
            {{"alt":"no size","image":{{"$type":"blob","ref":{{"$link":"{a}"}},"mimeType":"image/jpeg"}}}},
            {{"alt":"extra","image":{{"cid":"{b}","mimeType":"image/png","x":1}}}},
            {{"alt":"bad cid","image":{{"cid":"nope","mimeType":"image/png"}}}}
        ]}},"avatar":{{"$type":"blob","ref":{{"$link":"{b}"}},"mimeType":"image/webp","size":7}}}}"#
    );
    let refs = blob_refs(&drisl(&record)).unwrap();
    let a = Cid::parse(a).unwrap();
    let b = Cid::parse(&b).unwrap();
    // Map keys are in canonical order, shorter first: `embed` before
    // `avatar`.
    assert_eq!(
        refs,
        vec![
            BlobRef {
                cid: a,
                mime: "image/jpeg".into(),
                size: Some(10)
            },
            BlobRef {
                cid: b,
                mime: "image/png".into(),
                size: None
            },
            BlobRef {
                cid: b,
                mime: "image/webp".into(),
                size: Some(7)
            },
        ]
    );
    assert_eq!(blob_refs(&drisl(r#"{"text":"nothing"}"#)).unwrap(), vec![]);
    // The current form must have exactly its four fields, as the
    // reference's schema for it does.
    let extra = format!(
        r#"{{"image":{{"$type":"blob","ref":{{"$link":"{a}"}},"mimeType":"image/png","size":1,"alt":"x"}}}}"#
    );
    assert_eq!(blob_refs(&drisl(&extra)).unwrap(), vec![]);
    assert!(blob_refs(&[0xff]).is_err());
}

/// What a like is of has to be read out of it without a doubt, since a record may
/// be deleted for being of the same.
#[test]
fn what_a_like_or_a_follow_is_of() {
    let of = |json: &str| {
        let record = drisl(json);
        subject_of(&record).map(|(kind, subject)| (kind.to_owned(), subject.to_owned()))
    };
    for kind in ["app.bsky.feed.like", "app.bsky.feed.repost"] {
        let json = |subject: &str| format!(r#"{{"$type":"{kind}","subject":{subject}}}"#);
        assert_eq!(
            of(&json(
                r#"{"uri":"at://a/b/c","cid":"x","more":[{"uri":"d"}]}"#
            )),
            Some((kind.into(), "at://a/b/c".into()))
        );
        for other in [
            r#""at://a/b/c""#,
            r#"{"cid":"x"}"#,
            r#"{"uri":7}"#,
            r#"[{"uri":"at://a/b/c"}]"#,
            "null",
        ] {
            assert_eq!(of(&json(other)), None, "{kind} {other}");
        }
    }
    for kind in ["app.bsky.graph.follow", "app.bsky.graph.block"] {
        let json = |subject: &str| format!(r#"{{"$type":"{kind}","subject":{subject}}}"#);
        assert_eq!(
            of(&json(r#""did:plc:a""#)),
            Some((kind.into(), "did:plc:a".into()))
        );
        assert_eq!(of(&json(r#"{"uri":"did:plc:a"}"#)), None, "{kind}");
    }
    for other in [
        // There can be any number of these for the same subject.
        r#"{"$type":"app.bsky.graph.listitem","subject":"did:plc:a"}"#,
        r#"{"$type":"com.example.like","subject":{"uri":"at://a/b/c"}}"#,
        r#"{"subject":"did:plc:a"}"#,
        r#"{"$type":"app.bsky.graph.follow","of":{"subject":"did:plc:a"}}"#,
        r#"[{"$type":"app.bsky.graph.follow","subject":"did:plc:a"}]"#,
    ] {
        assert_eq!(of(other), None, "{other}");
    }
    assert_eq!(subject_of(b"\xff"), None);
    assert_eq!(subject_of(b""), None);
}
