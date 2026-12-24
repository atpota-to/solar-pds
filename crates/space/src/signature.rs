//! The signature on each request that a credential is used with.
//!
//! A credential on its own opens nothing. It names a key, and whoever uses it
//! shows that they hold that key by signing two headers of the request (RFC
//! 9421): the credential itself, and which account's repo it is brought for. A
//! server that is shown a credential can then not use it with another server.
//! The signature has no time in it and says nothing of the method, so one can
//! be used over and over with the same account for as long as the credential
//! lasts, which clients count on.
//!
//! ```text
//! Authorization: Atproto-Space-Credential {credential}
//! Atproto-Space-Audience: {DID}
//! Signature-Input: sig=("authorization" "atproto-space-audience");tag="atproto-space-credential"
//! Signature: sig=:{64 bytes in base64}:
//! ```
//!
//! What is signed is the two values as they came, and the parameters in their
//! normal form, whatever they are: see [`crate::fields`]. Times and a nonce may
//! be among them, and mean nothing here.
//!
//! Of the two signatures that exist for each message both are good. A browser's
//! keys make either, and nothing rests on there being one. That is also why the
//! check is the caller's to bring: it is done for each new request, and the
//! server has a quicker one than `solarpds_repo`'s.
//!
//! [`credential_headers`] makes such headers, for when this server is the one that asks.

use crate::fields::{Bare, Dictionary, Member};
use crate::kem::uncompressed;
use alloc::format;
use alloc::string::String;
use core::fmt;
use solarpds_repo::token::base64url;
use solarpds_repo::{PublicKey, SigningKey};
use solarpds_syntax::Did;

/// The tag that tells this signature from others on the same request.
const TAG: &str = "atproto-space-credential";
/// What it has to cover, in this order.
const COVERED: &str = "(\"authorization\" \"atproto-space-audience\")";
/// Its only algorithm, by the name that HTTP signatures have for it.
const ALGORITHM: &str = "ecdsa-p256-sha256";

/// Checks an ECDSA signature on P-256 with SHA-256, high S or low. The key is a
/// point with both its coordinates, as SEC1 writes it.
pub type Verify = fn(key: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool;

/// The four headers that a credential is used with, each with its lines joined
/// by commas. One that is not there is empty.
#[derive(Debug, Clone, Copy)]
pub struct CredentialUse<'h> {
    /// `Authorization`, with its scheme.
    pub authorization: &'h str,
    /// `Atproto-Space-Audience`: the account whose repo is asked for, or the
    /// authority for what only its server knows.
    pub audience: &'h str,
    /// `Signature-Input`.
    pub signature_input: &'h str,
    /// `Signature`.
    pub signature: &'h str,
}

/// Why a credential's use is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureError {
    /// One of the two headers that are signed is not there.
    Missing,
    /// `Atproto-Space-Audience` is not one DID.
    Audience,
    /// `Signature-Input` or `Signature` is not there, or is not a dictionary as
    /// RFC 9651 has it.
    Malformed,
    /// None of the signatures has the tag, or the one that has is not there.
    Unsigned,
    /// More than one has it.
    Several,
    /// It covers something else.
    Covers,
    /// It is made with another algorithm.
    Algorithm,
    /// It says it is made with another key than the credential's.
    KeyId,
    /// The credential's key is not on P-256.
    Key,
    /// It is not what the credential's key makes of these headers.
    Bad,
}

impl fmt::Display for SignatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SignatureError::Missing => {
                "A request with a space credential needs an Atproto-Space-Audience header beside \
                 its Authorization."
            }
            SignatureError::Audience => "The Atproto-Space-Audience header must be one DID.",
            SignatureError::Malformed => {
                "The Signature-Input or the Signature header is missing or not well formed."
            }
            SignatureError::Unsigned => {
                "The request has no signature with the tag atproto-space-credential."
            }
            SignatureError::Several => {
                "The request has more than one signature with the tag atproto-space-credential."
            }
            SignatureError::Covers => {
                "The signature must cover the authorization and atproto-space-audience headers, \
                 in that order, and nothing else."
            }
            SignatureError::Algorithm => {
                "The algorithm of the signature must be ecdsa-p256-sha256."
            }
            SignatureError::KeyId => "The keyid of the signature is not the credential's key.",
            SignatureError::Key => "The credential's key must be on P-256.",
            SignatureError::Bad => {
                "The signature was not made over these headers with the credential's key."
            }
        })
    }
}

impl core::error::Error for SignatureError {}

/// The three headers that a credential is used with beside its `Authorization`, made
/// with `key`, which the credential names. `audience` is a DID: see
/// [`CredentialUse::audience`]. The names are in small letters.
pub fn credential_headers(
    key: &SigningKey,
    authorization: &str,
    audience: &str,
) -> [(&'static str, String); 3] {
    let covered = format!("{COVERED};tag=\"{TAG}\"");
    let base = format!(
        "\"authorization\": {authorization}\n\"atproto-space-audience\": {audience}\n\
         \"@signature-params\": {covered}"
    );
    // Standard base64 with its padding, as a header has bytes.
    let mut signature = base64url(&key.sign(base.as_bytes()))
        .replace('-', "+")
        .replace('_', "/");
    while !signature.len().is_multiple_of(4) {
        signature.push('=');
    }
    [
        ("atproto-space-audience", audience.into()),
        ("signature-input", format!("sig={covered}")),
        ("signature", format!("sig=:{signature}:")),
    ]
}

impl CredentialUse<'_> {
    /// Checks that whoever sent these headers holds `key`, the one that the
    /// credential names: [`crate::Token::cnf`].
    ///
    /// Whether the credential is good, and whether the audience is the account
    /// that is asked for, is not looked at. Other signatures in the headers are
    /// passed over as long as they read.
    pub fn check(&self, key: &PublicKey, verify: Verify) -> Result<(), SignatureError> {
        let [authorization, audience] =
            [self.authorization, self.audience].map(|value| value.trim_matches([' ', '\t']));
        if authorization.is_empty() || audience.is_empty() {
            return Err(SignatureError::Missing);
        }
        Did::new(audience).map_err(|_| SignatureError::Audience)?;
        // A field that is not there has no members, which reads.
        let read = |field| Dictionary::read(field).map_err(|_| SignatureError::Malformed);
        let (inputs, signatures) = (read(self.signature_input)?, read(self.signature)?);

        let mut tagged = inputs.tagged(TAG);
        let (label, list) = tagged.next().ok_or(SignatureError::Unsigned)?;
        if tagged.next().is_some() {
            return Err(SignatureError::Several);
        }
        let signature = match signatures.get(label) {
            Some(Member::One(item)) if item.params.is_empty() => match &item.bare {
                Bare::Bytes(signature) => signature,
                _ => return Err(SignatureError::Unsigned),
            },
            _ => return Err(SignatureError::Unsigned),
        };
        if !list.covers(COVERED) {
            return Err(SignatureError::Covers);
        }
        let says = |name| (list.params.get(name).is_some()).then(|| list.params.text(name));
        if says("alg").is_some_and(|alg| alg != Some(ALGORITHM)) {
            return Err(SignatureError::Algorithm);
        }
        let PublicKey::P256(point) = key else {
            return Err(SignatureError::Key);
        };
        if says("keyid").is_some_and(|id| id != Some(&key.to_did_key())) {
            return Err(SignatureError::KeyId);
        }

        let params = list.normal();
        let base = format!(
            "\"authorization\": {authorization}\n\"atproto-space-audience\": {audience}\n\
             \"@signature-params\": {params}"
        );
        let signature = signature.as_slice().try_into();
        let signature: &[u8; 64] = signature.map_err(|_| SignatureError::Bad)?;
        let point = uncompressed(point).ok_or(SignatureError::Key)?;
        if verify(&point, base.as_bytes(), signature) {
            Ok(())
        } else {
            Err(SignatureError::Bad)
        }
    }
}
