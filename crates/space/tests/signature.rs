//! Whether a request with a credential is signed as it must be, held to what
//! the reference says of each.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{Rng, damage, vectors};
use p256::ecdsa::VerifyingKey;
use p256::ecdsa::signature::Verifier;
use solarpds_repo::PublicKey;
use solarpds_space::{CredentialUse, SignatureError};

/// The curve library's own check, which takes both signatures.
fn verify(key: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool {
    let signature = p256::ecdsa::Signature::from_slice(signature);
    let key = VerifyingKey::from_sec1_bytes(key).unwrap();
    signature.is_ok_and(|signature| key.verify(message, &signature).is_ok())
}

/// Checks a case's headers, with nothing for one that is not there.
fn check(case: &serde_json::Value) -> Result<(), SignatureError> {
    let header = |name: &str| case["headers"][name].as_str().unwrap_or_default();
    let key = PublicKey::from_did_key(case["cnf_kid"].as_str().unwrap()).unwrap();
    CredentialUse {
        authorization: header("authorization"),
        audience: header("atproto-space-audience"),
        signature_input: header("signature-input"),
        signature: header("signature"),
    }
    .check(&key, verify)
}

/// What the reference's words for a refusal are here.
fn named(message: &str) -> SignatureError {
    for (theirs, ours) in [
        (r#"missing or malformed "a"#, SignatureError::Missing),
        (
            "missing or malformed signature headers",
            SignatureError::Malformed,
        ),
        // It trips over these, and its PDS answers with a 500.
        ("Invalid base64 string", SignatureError::Malformed),
        (
            "missing or malformed signature with tag",
            SignatureError::Unsigned,
        ),
        ("more than one signature", SignatureError::Several),
        ("signature must cover exactly", SignatureError::Covers),
        ("signature algorithm must be", SignatureError::Algorithm),
        ("signature keyid does not match", SignatureError::KeyId),
        ("signature key must be", SignatureError::Key),
        ("invalid HTTP message signature", SignatureError::Bad),
    ] {
        if message.starts_with(theirs) {
            return ours;
        }
    }
    panic!("no such message: {message}");
}

/// Where this answers otherwise than the reference.
const OTHERWISE: [(&str, Result<(), SignatureError>); 9] = [
    // RFC 9651 has one normal form for each value, and the reference's library
    // another for these two.
    ("x=1.0 signed as 1.0, as RFC 9651 has it", Ok(())),
    (
        "x=1.0 signed as 1, as the reference writes it",
        Err(SignatureError::Bad),
    ),
    (
        "byte sequence parameter without padding, signed with it",
        Ok(()),
    ),
    (
        "byte sequence parameter without padding, signed as written",
        Err(SignatureError::Bad),
    ),
    // The reference's PDS refuses it, before it looks at the signature.
    (
        "two audiences on one line, signed so",
        Err(SignatureError::Audience),
    ),
    // A header that is not there has no signatures, and neither has an empty one.
    ("no Signature-Input", Err(SignatureError::Unsigned)),
    ("no Signature", Err(SignatureError::Unsigned)),
    // One thing wrong refuses the whole field, whosever it is. The reference
    // finds out only once it looks at the bytes, which it does not here.
    (
        "another signature whose base64 is short",
        Err(SignatureError::Malformed),
    ),
    // Node gives an array for some headers. Here there are only lines.
    ("header given as an array", Err(SignatureError::Unsigned)),
];

#[test]
fn every_request_is_judged_as_the_reference_judges_it() {
    let (mut good, mut refused, mut otherwise) = (0, 0, 0);
    for case in vectors("credential-signature.json")["cases"]
        .as_array()
        .unwrap()
    {
        let name = case["name"].as_str().unwrap();
        let ours = check(case);
        if let Some((_, want)) = OTHERWISE.iter().find(|(n, _)| *n == name) {
            assert_eq!(ours, *want, "{name}");
            otherwise += 1;
        } else if case["accepted"] == true {
            assert_eq!(ours, Ok(()), "{name}");
            good += 1;
        } else {
            let why = named(case["message"].as_str().unwrap());
            assert_eq!(ours, Err(why), "{name}");
            refused += 1;
        }
    }
    assert_eq!((good, refused, otherwise), (24, 53, 9));
}

/// What a signature is over cannot be changed and stay signed, and whatever
/// else is changed in the headers does not matter or is refused.
#[test]
fn a_damaged_request_is_refused_unless_the_same_is_signed() {
    let file = vectors("credential-signature.json");
    let headers = &file["cases"][0]["headers"];
    let key = PublicKey::from_did_key(file["cases"][0]["cnf_kid"].as_str().unwrap()).unwrap();
    let names = [
        "authorization",
        "atproto-space-audience",
        "signature-input",
        "signature",
    ];
    let whole = names.map(|name| headers[name].as_str().unwrap());
    let mut rng = Rng::new(9);
    let mut good = [0; 4];
    for _ in 0..3_000 {
        let which = rng.index(4);
        let bytes = damage(&mut rng, whole[which].as_bytes(), b"()\";=:?*, \t\\09+/-");
        let Ok(changed) = String::from_utf8(bytes) else {
            continue;
        };
        let mut sent = whole;
        sent[which] = &changed;
        let [authorization, audience, signature_input, signature] = sent;
        let used = CredentialUse {
            authorization,
            audience,
            signature_input,
            signature,
        };
        if used.check(&key, verify).is_ok() {
            good[which] += 1;
            if which < 2 {
                assert_eq!(changed.trim_matches([' ', '\t']), whole[which]);
            }
        }
    }
    // Spaces, another label for both, and text that was put back.
    assert!(good[2] > 0 && good[3] > 0, "{good:?}");
}
