//! Review of 31de3cc: `atproto_key` says it takes the key "as the
//! reference and indigo take it", but it ignores the method's `type`, which
//! both read, and the `controller`, which indigo reads.
//!
//! probes/atproto-key-compare.mjs (the reference, @atproto/identity 0.5.28,
//! `getKey`) and probes/atproto-key-indigo (indigo's
//! `ParseIdentity(...).PublicKey()`) give these answers for the documents
//! below (probes/atproto-key-docs.json):
//!
//! - `EcdsaSecp256k1VerificationKey2019` with the legacy raw key: both find
//!   key A. `atproto_key` finds nothing, so `solarpds identity` refuses the
//!   document and `Store::write` skips its check.
//! - a multikey typed `JsonWebKey2020`: both find no key. `atproto_key`
//!   finds A, so `Store::write` signs commits that no relay can verify.
//! - `#atproto` under another controller first, then the DID's own: the
//!   reference takes A, indigo B. They disagree; the comment should not
//!   claim both.
//!
//! The first two existed before this commit; the commit rewrote this
//! function and its comment without them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_drisl::from_json;
use solarpds_repo::atproto_key;

const DID: &str = "did:web:pds.example.com";
/// Secp256k1 key A, as a multikey and as the legacy raw compressed key.
const A: &str = "zQ3shwHumvS5V25E5TWV31ZjmdxVPYcArkvj9NYbdTKfNazy3";
const A_LEGACY: &str = "z2BLkm5Hc1hS1CDQocdUripN7wtqytUNgcScqq9yzFNX7K";

fn key_of(method: &str) -> Option<String> {
    let doc = from_json(
        format!(r#"{{"id":"{DID}","verificationMethod":[{method}]}}"#).as_bytes(),
    )
    .unwrap();
    atproto_key(&doc).map(|k| k.to_multikey())
}

#[test]
fn a_legacy_typed_key_is_read_as_the_reference_and_indigo_read_it() {
    let found = key_of(&format!(
        r##"{{"id":"#atproto","type":"EcdsaSecp256k1VerificationKey2019","controller":"{DID}","publicKeyMultibase":"{A_LEGACY}"}}"##
    ));
    assert_eq!(
        found.as_deref(),
        Some(A),
        "the reference and indigo both find key A in this document"
    );
}

#[test]
fn a_key_of_a_type_neither_reads_is_not_taken() {
    let found = key_of(&format!(
        r##"{{"id":"#atproto","type":"JsonWebKey2020","controller":"{DID}","publicKeyMultibase":"{A}"}}"##
    ));
    assert_eq!(
        found, None,
        "the reference and indigo both find no key in this document, so no relay can \
         verify a commit signed with A"
    );
}
