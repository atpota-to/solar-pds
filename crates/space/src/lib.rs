//! The rules of spaces (signatures).
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

use solarpds_repo::PublicKey;

mod blake3;
mod commit;
mod fields;
mod kem;
mod lthash;
mod mac;
mod policy;
mod tokens;

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

pub use commit::{COMMIT_VERSION, Commit, CommitError, REPO_ARCHIVE_TYPE};
pub use kem::KemKey;
pub use lthash::{SetHash, TooLong};
pub use mac::{MacError, MacHeaders, MacRequest, Profile, record_header};
pub use policy::{
    Access, Apps, Decision, MEMBER_COLLECTION, Member, POLICY_COLLECTION, POLICY_RKEY, Policy,
    PolicyError, member_rkey, reserved, rkey_member,
};
pub use tokens::{
    CLOCK_SKEW_SECS, CREDENTIAL_SECS, DELEGATION_SECS, Kind, MAX_CREDENTIAL_SECS,
    MAX_DELEGATION_SECS, MAX_TOKEN_LEN, Token, TokenError, credential_claims, delegation_claims,
    sign_token,
};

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
