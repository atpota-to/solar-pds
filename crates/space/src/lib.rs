//! The rules of spaces (signatures).
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

mod blake3;
mod commit;
mod fields;
mod kem;
mod lthash;
mod mac;
mod policy;
mod signature;
pub mod star;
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
pub use signature::{CredentialUse, SignatureError, Verify};
pub use tokens::{
    CLOCK_SKEW_SECS, CREDENTIAL_SECS, DELEGATION_SECS, Kind, MAX_CREDENTIAL_SECS,
    MAX_DELEGATION_SECS, MAX_TOKEN_LEN, Token, TokenError, credential_claims, delegation_claims,
    sign_token,
};
