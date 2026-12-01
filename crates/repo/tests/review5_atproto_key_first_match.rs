//! Review of a946f79: `atproto_key` passes over an `#atproto` method it
//! cannot read and takes a later one, where the reference and indigo stop
//! at the first.
//!
//! The reference (`@atproto/common-web` `getVerificationMaterial`, via
//! `findItemById`) takes the first verification method whose id is
//! `#atproto` or `<did>#atproto`; if that one has no `publicKeyMultibase`,
//! the document has no signing key. indigo (`identity.ParseIdentity`) keeps
//! the first method per fragment and `PublicKey()` then fails on it. Both
//! mean a relay cannot verify the account's commits. `atproto_key`
//! (crates/repo/src/keys.rs) uses `find_map`, which skips a matching method
//! without a key, or with one it cannot parse, and returns the next. So
//! `Store::write`'s check, there to refuse commits every relay would refuse,
//! passes them. probes/atproto-key-reference.mjs shows the reference's
//! answer for the same document.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::from_json;
use solarpds_repo::{Curve, SigningKey, atproto_key};

const DID: &str = "did:web:pds.example.com";

fn doc(methods: &str) -> solarpds_drisl::Value {
    from_json(format!(r#"{{"id":"{DID}","verificationMethod":[{methods}]}}"#).as_bytes()).unwrap()
}

#[test]
fn the_first_atproto_method_is_the_one() {
    let key = SigningKey::from_bytes(Curve::K256, &[0x4d; 32])
        .unwrap()
        .public()
        .to_multikey();
    // The first `#atproto` method has no key; a second one has ours.
    let no_key = doc(&format!(
        r##"{{"id":"#atproto","type":"Multikey","controller":"{DID}"}},
            {{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{key}"}}"##
    ));
    assert_eq!(
        atproto_key(&no_key).map(|k| k.to_multikey()),
        None,
        "the reference finds no signing key in this document"
    );
    // The first has a key that cannot be read.
    let unreadable = doc(&format!(
        r##"{{"id":"#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"zNotAKey"}},
            {{"id":"{DID}#atproto","type":"Multikey","controller":"{DID}","publicKeyMultibase":"{key}"}}"##
    ));
    assert_eq!(
        atproto_key(&unreadable).map(|k| k.to_multikey()),
        None,
        "the reference finds no usable signing key in this document"
    );
}
