//! The rules of spaces (signatures).
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use solarpds_drisl::Value;
use solarpds_repo::PublicKey;
use solarpds_syntax::{Did, Nsid, SpaceRef, Tid};

mod blake3;
mod lthash;
pub use lthash::{SetHash, TooLong};

/// A commit, which is never signed.
#[derive(Debug, Clone, Copy)]
pub struct Commit<'a> {
    pub repo: Did<'a>,
    pub space: SpaceRef<'a>,
    pub rev: Tid,
    pub data: [u8; 32],
}
impl Commit<'_> {
    pub fn json(&self) -> Value {
        Value::Null
    }
    pub fn star_meta(&self) -> Vec<u8> {
        Vec::new()
    }
    pub fn header(&self) -> String {
        String::new()
    }
}

pub mod star {
    use alloc::vec::Vec;
    pub fn head(_meta: &[u8], _out: &mut Vec<u8>) {}
    pub fn pair(_key: &[u8], _value: &[u8], _out: &mut Vec<u8>) {}
    pub fn end(_out: &mut Vec<u8>) {}
    #[derive(Debug, Clone, Copy)]
    pub struct Limits {
        pub meta: usize,
        pub key: usize,
        pub value: usize,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum StarError {
        Malformed,
        TooLarge,
        OutOfOrder,
        CutShort,
    }
    /// Something read; each borrows the reader until the next is asked for.
    #[derive(Debug)]
    pub enum Item<'r> {
        Meta(&'r [u8]),
        Pair { key: &'r [u8], value: &'r [u8] },
        End,
    }
    /// Fed bytes by its caller, since there is no `Read` without std.
    #[derive(Debug)]
    pub struct Reader {
        held: Vec<u8>,
        limits: Limits,
    }
    impl Reader {
        pub fn new(limits: Limits) -> Reader {
            Reader {
                held: Vec::new(),
                limits,
            }
        }
        pub fn feed(&mut self, bytes: &[u8]) {
            self.held.extend_from_slice(bytes);
        }
        /// `None` if more bytes are needed first.
        pub fn next(&mut self) -> Result<Option<Item<'_>>, StarError> {
            let _ = self.limits;
            Ok(None)
        }
        /// The archive ended: an error unless `Item::End` was given.
        pub fn finish(self) -> Result<(), StarError> {
            Err(StarError::CutShort)
        }
    }
}

/// The key a MAC's key is agreed with.
#[derive(Clone)]
pub struct KemKey(p256::NonZeroScalar);
impl core::fmt::Debug for KemKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("KemKey")
    }
}
impl KemKey {
    pub fn from_bytes(bytes: &[u8; 32]) -> Option<KemKey> {
        p256::NonZeroScalar::try_from(&bytes[..]).ok().map(KemKey)
    }
    pub fn public(&self) -> PublicKey {
        PublicKey::P256(p256::ecdsa::VerifyingKey::from(
            p256::PublicKey::from_secret_scalar(&self.0),
        ))
    }
    /// The export of HPKE's export-only mode, `None` for a point that is no good.
    pub fn export(&self, key_share: &[u8]) -> Option<[u8; 32]> {
        let theirs = p256::PublicKey::from_sec1_bytes(key_share).ok()?;
        let point =
            (p256::ProjectivePoint::from(*theirs.as_affine()) * self.0.as_ref()).to_affine();
        use p256::elliptic_curve::sec1::ToEncodedPoint;
        let mut out = [0; 32];
        out.copy_from_slice(point.to_encoded_point(false).x()?);
        Some(out)
    }
}

/// Which of the two things is covered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Commit,
    Record,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacError {
    Malformed,
    KeyShare,
    Unsupported,
}
/// A MAC that was asked for.
#[derive(Debug, Clone)]
pub struct MacRequest {
    pub key_share: Vec<u8>,
    label: String,
    params: String,
}
impl MacRequest {
    pub fn find(accept_signature: &str, profile: Profile) -> Result<Option<MacRequest>, MacError> {
        let _ = (accept_signature, profile);
        Ok(None)
    }
    /// `mac_key` is [`KemKey::export`]'s, which its caller may remember.
    pub fn answer(&self, mac_key: &[u8; 32], covered: String) -> MacHeaders {
        let _ = (mac_key, &self.params);
        MacHeaders {
            covered: ("Atproto-Space-Commit", covered),
            signature_input: String::new(),
            signature: self.label.clone(),
        }
    }
}
#[derive(Debug, Clone)]
pub struct MacHeaders {
    pub covered: (&'static str, String),
    pub signature_input: String,
    pub signature: String,
}

/// The four headers of a credential's use, each with its lines joined.
#[derive(Debug, Clone, Copy)]
pub struct CredentialUse<'h> {
    pub authorization: &'h str,
    pub audience: &'h str,
    pub signature_input: &'h str,
    pub signature: &'h str,
}
/// Checks a P-256 signature, high S or low.
pub type Verify = fn(key: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureError {
    Missing,
    Malformed,
    Audience,
    Bad,
}
impl CredentialUse<'_> {
    pub fn check(&self, key: &PublicKey, verify: Verify) -> Result<(), SignatureError> {
        let _ = (key, verify, self.audience);
        Err(SignatureError::Bad)
    }
}

/// The two tokens of spaces. An app's attestation is in `solarpds-oauth`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Delegation,
    Credential,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenError {
    Malformed,
    Kind,
    Expired,
    TooLong,
    BadSignature,
}
#[derive(Debug, Clone)]
pub struct Token<'t> {
    pub iss: String,
    pub sub: String,
    pub aud: Option<String>,
    pub cnf: Option<PublicKey>,
    pub jti: String,
    pub iat: Option<u64>,
    pub exp: u64,
    pub client_id: Option<String>,
    signed: &'t str,
    signature: Vec<u8>,
}
impl<'t> Token<'t> {
    pub fn read(kind: Kind, jwt: &'t str) -> Result<Token<'t>, TokenError> {
        let _ = (kind, jwt);
        Err(TokenError::Malformed)
    }
    pub fn in_time(&self, now_secs: u64) -> Result<(), TokenError> {
        let _ = now_secs;
        Err(TokenError::Expired)
    }
    pub fn signed_by(&self, key: &PublicKey) -> Result<(), TokenError> {
        key.verify(self.signed.as_bytes(), &self.signature)
            .map_err(|_| TokenError::BadSignature)
    }
}
pub fn delegation_claims(
    iss: Did<'_>,
    space: SpaceRef<'_>,
    client_id: Option<&str>,
    jti: &str,
    now_secs: u64,
) -> Vec<u8> {
    let _ = (iss, space, client_id, jti, now_secs);
    Vec::new()
}
pub fn credential_claims(
    space: SpaceRef<'_>,
    key: &PublicKey,
    jti: &str,
    now_secs: u64,
    lasts: u64,
) -> Vec<u8> {
    let _ = (space, key, jti, now_secs, lasts);
    Vec::new()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub read: bool,
    pub write: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Policy {
    Personal,
    Member { public_read: bool, apps: Apps },
    Managed { app: String, apps: Apps },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Apps {
    Any,
    Listed(Vec<String>),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Yes,
    No,
    AskManagingApp,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    Unsupported,
    Invalid(String),
}
impl Policy {
    pub fn read(value: &Value) -> Result<Policy, PolicyError> {
        let _ = value;
        Ok(Policy::Personal)
    }
    pub fn json(&self) -> Value {
        Value::Null
    }
    pub fn may(
        &self,
        authority: Did<'_>,
        who: Option<Did<'_>>,
        member: Option<Member>,
        access: Access,
    ) -> Decision {
        let _ = (authority, who, member, access);
        Decision::No
    }
    pub fn app_may(&self, client_id: Option<&str>) -> bool {
        let _ = client_id;
        false
    }
}
/// Whether clients may not write a collection themselves.
pub fn reserved(collection: Nsid<'_>) -> bool {
    matches!(
        collection.as_str(),
        "com.atproto.space.policy" | "com.atproto.memberspace.member"
    )
}
