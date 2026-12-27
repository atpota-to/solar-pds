//! The rules of atproto's permissioned spaces ([proposal 0016]), apart from any
//! server: what each thing that is said about a space looks like, and what
//! makes it good.
//!
//! A space is a set of repos that are not public, one for each account that
//! writes in it. An account's own server keeps its repo. The server of the
//! space's authority says who may read, and knows who writes.
//!
//! What is in a repo:
//!
//! - [`SetHash`] says what records it has, and [`Commit`] at which revision.
//! - [`star`] writes and reads the archives a repo travels in, and [`meta`]
//!   those that a space's own state does.
//!
//! Who may read it:
//!
//! - [`Policy`] says who may, and whose writes count.
//! - [`Token`] reads the two tokens that this comes to: the one that says for
//!   whom an app asks, and the credential it gets for that.
//! - [`CredentialUse`] checks that whoever brings a credential holds its key.
//!
//! And how those who are answered know that the answer is true:
//!
//! - [`MacRequest`] is what they ask with, and [`KemKey`] agrees with them on
//!   the key of the MAC they get.
//!
//! What a space and a record in one are called is [`solarpds_syntax::SpaceRef`].
//! The rules of an app's attestation of itself are those of OAuth, and are in
//! `solarpds-oauth`.
//!
//! Nearly everything read here comes from somebody unknown. So what is read has
//! a limit to its length, is refused when it is not written as it must be, and
//! says why it was refused in an error that has a plain sentence.
//!
//! Nothing here does I/O or reads a clock: the time is always given. Nor does
//! anything here remember. That a token is taken once, that a credential has
//! been revoked, or that a space is one of this server's is for the caller to see to.
//! Like the crates below it, it needs no operating system.
//!
//! [proposal 0016]: https://github.com/bluesky-social/proposals/tree/main/0016-permissioned-data
#![no_std]

extern crate alloc;

mod blake3;
mod commit;
mod fields;
mod kem;
mod lthash;
mod mac;
pub mod meta;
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
    Access, Apps, Decision, MAX_APPS_LEN, MEMBER_COLLECTION, Member, POLICY_COLLECTION,
    POLICY_RKEY, Policy, PolicyError, member_rkey, reserved, rkey_member,
};
pub use signature::{CredentialUse, SignatureError, Verify, credential_headers};
pub use tokens::{
    CLOCK_SKEW_SECS, CREDENTIAL_SECS, DELEGATION_SECS, Kind, MAX_CREDENTIAL_SECS,
    MAX_DELEGATION_SECS, MAX_TOKEN_LEN, Token, TokenError, credential_claims, delegation_claims,
    sign_token,
};
