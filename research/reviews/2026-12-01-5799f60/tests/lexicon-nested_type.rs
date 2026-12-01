//! How `$type` inside a record is taken, against the reference's
//! `@atproto/lex-schema` 0.4.0 (what @atproto/pds 0.6.1 validates with):
//!
//! - A field that refers to an object definition (`"type": "ref"`, as a
//!   like's `subject` refers to com.atproto.repo.strongRef) is a typed
//!   object there: a `$type` it holds must be that definition's name
//!   (`TypedObjectSchema`). Here (`Check::check`, "ref") the `$type` is not
//!   looked at, so a subject typed as a post, or as
//!   `com.atproto.repo.strongRef#main`, is `valid`.
//! - A union member is chosen by its `$type` exactly as written
//!   (`TypedUnionSchema.validatorsMap`): `app.bsky.embed.images#main` is no
//!   member, and an open union takes it unchecked. Here (`"union"`) it is
//!   taken as app.bsky.embed.images and checked as one, so a record the
//!   reference takes is refused.
//!
//! Both confirmed against the reference PDS run on this machine
//! (probes/reference-records.py). The finding tests expect the reference's
//! answer; the control writes what both agree on.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::{Value, from_json};
use solarpds_lexicon::{Checked, builtin};

const AT: &str = "2026-12-01T00:00:00.000Z";
const CID: &str = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
const URI: &str = "at://did:plc:ewvi7nxzyoun6zhxrhs64oiz/app.bsky.feed.post/3kaaaaaaaaaa2";

fn check(collection: &str, json: &str) -> Result<Checked, String> {
    let record: Value = from_json(json.as_bytes()).unwrap();
    builtin()
        .validate_record(collection, "3kaaaaaaaaaa2", &record)
        .map_err(|e| e.0)
}

fn like(subject_type: Option<&str>) -> String {
    let typed = subject_type.map_or(String::new(), |t| format!(r#""$type":"{t}","#));
    format!(
        r#"{{"$type":"app.bsky.feed.like","createdAt":"{AT}","subject":{{{typed}"uri":"{URI}","cid":"{CID}"}}}}"#
    )
}

#[test]
fn a_strong_ref_typed_as_something_else_is_refused() {
    let got = check("app.bsky.feed.like", &like(Some("app.bsky.feed.post")));
    assert!(
        got.is_err(),
        "a like whose subject says it is an app.bsky.feed.post is {got:?}; \
         the reference refuses it ($type must be com.atproto.repo.strongRef)"
    );
}

#[test]
fn a_strong_ref_typed_with_main_is_refused() {
    let got = check(
        "app.bsky.feed.like",
        &like(Some("com.atproto.repo.strongRef#main")),
    );
    assert!(
        got.is_err(),
        "a like whose subject says com.atproto.repo.strongRef#main is {got:?}; \
         the reference refuses it"
    );
}

#[test]
fn a_union_member_named_with_main_is_not_a_member() {
    let post = format!(
        r#"{{"$type":"app.bsky.feed.post","text":"hi","createdAt":"{AT}","embed":{{"$type":"app.bsky.embed.images#main"}}}}"#
    );
    let got = check("app.bsky.feed.post", &post);
    assert_eq!(
        got,
        Ok(Checked::Valid),
        "an embed named app.bsky.embed.images#main is checked as an image embed here; \
         the reference finds no such member and, the union being open, takes the post"
    );
}

#[test]
fn types_both_agree_on() {
    // The control.
    for subject_type in [None, Some("com.atproto.repo.strongRef")] {
        assert_eq!(
            check("app.bsky.feed.like", &like(subject_type)),
            Ok(Checked::Valid)
        );
    }
    let post = format!(
        r#"{{"$type":"app.bsky.feed.post","text":"hi","createdAt":"{AT}","embed":{{"$type":"com.example.embed"}}}}"#
    );
    assert_eq!(check("app.bsky.feed.post", &post), Ok(Checked::Valid));
    let images = format!(
        r#"{{"$type":"app.bsky.feed.post","text":"hi","createdAt":"{AT}","embed":{{"$type":"app.bsky.embed.images"}}}}"#
    );
    assert!(check("app.bsky.feed.post", &images).is_err());
}
