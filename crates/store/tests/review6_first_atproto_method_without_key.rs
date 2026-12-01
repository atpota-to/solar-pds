//! Review of 31de3cc: `atproto_key` now stops at the first `#atproto`
//! method, but `Store::write` still signs commits that every relay refuses
//! when that method has no key it can read.
//!
//! The test added with the change (crates/repo/tests/
//! review5_atproto_key_first_match.rs) explains why it matters: "So
//! `Store::write`'s check, there to refuse commits every relay would
//! refuse, passes them." After the change `atproto_key` returns `None` for
//! such a document, and `Store::write` (crates/store/src/write.rs) refuses
//! only `atproto_key(&doc).is_some_and(|named| named != key.public())`, so
//! `None` passes: the commit is signed, put in the log and sent to relays,
//! which find no usable key (the reference's `getVerificationMaterial`
//! returns nothing for the first method; indigo's `ParseIdentity` keeps the
//! first and `PublicKey()` fails on it).
//!
//! A store can hold such a document: `solarpds identity --any-key` stores
//! it, and so did any version before this one, when `atproto_key` found the
//! later method's key and the CLI's own check passed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use common::TempDir;
use solarpds_drisl::Encoder;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::{RecordWrite, Store, WriteError};

const DID: &str = "did:plc:ffffffffffffffffffffffff";
const START: u64 = 1_800_000_000_000_000;

#[test]
fn a_document_whose_first_atproto_method_has_no_key_signs_nothing() {
    let dir = TempDir::new("rev6-first-method-no-key");
    let store = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x51; 32]).unwrap();
    store.create_account(DID, &key, START).unwrap();
    let ours = key.public().to_multikey();
    let json = format!(
        r##"{{"id":"{DID}","alsoKnownAs":["at://f.test"],"verificationMethod":[
            {{"id":"#atproto","type":"Multikey","controller":"{DID}"}},
            {{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{ours}"}}]}}"##
    );
    let mut doc = Vec::new();
    assert!(
        solarpds_drisl::from_json(json.as_bytes())
            .unwrap()
            .encode(&mut doc)
    );
    store
        .set_identity(DID, Some("f.test"), &doc, START + 1)
        .unwrap();
    let mut record = Vec::new();
    Encoder::new(&mut record)
        .map(2)
        .text("text")
        .text("hello")
        .text("$type")
        .text("app.bsky.feed.post");
    let written = store.write(
        DID,
        &[RecordWrite::Create {
            collection: "app.bsky.feed.post",
            rkey: "3kaaaaaaaaaa2",
            record: &record,
        }],
        START + 2,
    );
    assert!(
        matches!(written, Err(WriteError::KeyNotInDocument)),
        "a commit was signed although the document's first #atproto method has no key, so \
         no relay can verify it: {written:?}"
    );
}
