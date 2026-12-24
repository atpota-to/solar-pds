//! The headers that this server itself makes for a credential, held against the check
//! that it makes of other people's.

#![allow(clippy::unwrap_used)]

use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use solarpds_repo::{Curve, SigningKey};
use solarpds_space::{CredentialUse, SignatureError, credential_headers};

/// Whether a signature is good, by a library that this server does not use for it.
fn verify(key: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool {
    let (Ok(key), Ok(signature)) = (
        VerifyingKey::from_sec1_bytes(key),
        Signature::from_slice(signature),
    ) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

#[test]
fn what_is_made_here_is_good_for_this_credential_key_and_account_alone() {
    let authorization = "Atproto-Space-Credential a.b.c";
    let audience = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    let other = SigningKey::from_bytes(Curve::P256, &[200; 32]).unwrap();
    // Many keys, for signatures with every letter of the alphabet that bytes are written in.
    for n in 1..60u8 {
        let key = SigningKey::from_bytes(Curve::P256, &[n; 32]).unwrap();
        let headers = credential_headers(&key, authorization, audience);
        let names = headers.each_ref().map(|(name, _)| *name);
        assert_eq!(
            names,
            ["atproto-space-audience", "signature-input", "signature"]
        );
        let [shown_to, input, signature] = headers.each_ref().map(|(_, value)| value.as_str());
        assert_eq!(shown_to, audience);
        assert_eq!(signature.len(), "sig=::".len() + 88);
        let used = CredentialUse {
            authorization,
            audience,
            signature_input: input,
            signature,
        };
        assert_eq!(used.check(&key.public(), verify), Ok(()));
        let bad = Err(SignatureError::Bad);
        assert_eq!(used.check(&other.public(), verify), bad);
        let elsewhere = CredentialUse {
            audience: "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb",
            ..used
        };
        assert_eq!(elsewhere.check(&key.public(), verify), bad);
        let another = CredentialUse {
            authorization: "Atproto-Space-Credential a.b.d",
            ..used
        };
        assert_eq!(another.check(&key.public(), verify), bad);
    }
}
