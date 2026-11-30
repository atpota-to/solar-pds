//! Signed commits: the top of a repo.

use crate::keys::{BadSignature, PublicKey, SigningKey};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{Cid, Codec, Decoder, Encoder, Error as DrislError};
use solarpds_syntax::{Did, Tid};

/// The only repo format version in use.
pub const VERSION: i64 = 3;

/// The length of a commit's signature, in bytes.
pub const SIGNATURE_LEN: usize = 64;

/// Why some bytes are not a valid commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitError {
    /// The bytes are not canonical DRISL, or a field has the wrong type.
    Encoding(DrislError),
    /// The commit does not have exactly the fields `did`, `rev`, `sig`,
    /// `data`, `prev` and `version`.
    Fields,
    /// The version is not 3.
    Version,
    /// The `did` field is not a DID.
    Did,
    /// The `rev` field is not a TID.
    Rev,
    /// A link that does not have the DRISL content type.
    LinkCodec,
    /// A signature that is not 64 bytes. Both curves atproto uses give
    /// signatures of exactly that length, so anything else can never verify.
    SignatureLength,
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommitError::Encoding(e) => write!(f, "commit encoding: {e}"),
            CommitError::Fields => f.write_str("commit has unexpected or missing fields"),
            CommitError::Version => f.write_str("commit version is not 3"),
            CommitError::Did => f.write_str("commit does not name a valid DID"),
            CommitError::Rev => f.write_str("commit revision is not a TID"),
            CommitError::LinkCodec => f.write_str("commit links to something that is not DRISL"),
            CommitError::SignatureLength => f.write_str("commit signature is not 64 bytes"),
        }
    }
}

impl core::error::Error for CommitError {}

impl From<DrislError> for CommitError {
    fn from(e: DrislError) -> Self {
        CommitError::Encoding(e)
    }
}

/// A signed commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// The account the repo belongs to.
    pub did: String,
    /// The revision: a TID that only ever goes up.
    pub rev: Tid,
    /// The root of the repo's tree.
    pub data: Cid,
    /// The previous commit. Present as a field in every version 3 commit and
    /// almost always null.
    pub prev: Option<Cid>,
    /// The signature over the commit without this field.
    pub sig: Vec<u8>,
}

fn expect_key(d: &mut Decoder<'_>, want: &str) -> Result<(), CommitError> {
    if d.text()? == want {
        Ok(())
    } else {
        Err(CommitError::Fields)
    }
}

impl Commit {
    /// Decodes a signed commit.
    ///
    /// This is strict: exactly the six fields of a version 3 commit, in
    /// canonical order. A commit that passes encodes back to the same bytes.
    /// Unknown extra fields are refused, because the signature covers a
    /// re-encoding of the known fields and would not cover them.
    pub fn decode(bytes: &[u8]) -> Result<Commit, CommitError> {
        let mut d = Decoder::new(bytes);
        if d.map_len()? != 6 {
            return Err(CommitError::Fields);
        }
        // Canonical order: shorter keys first, then byte by byte.
        expect_key(&mut d, "did")?;
        let did = d.text()?;
        Did::new(did).map_err(|_| CommitError::Did)?;
        expect_key(&mut d, "rev")?;
        let rev = Tid::parse(d.text()?).map_err(|_| CommitError::Rev)?;
        expect_key(&mut d, "sig")?;
        let sig = d.bytes()?;
        if sig.len() != SIGNATURE_LEN {
            return Err(CommitError::SignatureLength);
        }
        expect_key(&mut d, "data")?;
        let data = d.cid()?;
        expect_key(&mut d, "prev")?;
        let prev = d.cid_or_null()?;
        expect_key(&mut d, "version")?;
        if d.int()? != VERSION {
            return Err(CommitError::Version);
        }
        d.finish()?;
        if data.codec() != Codec::Drisl || prev.is_some_and(|p| p.codec() != Codec::Drisl) {
            return Err(CommitError::LinkCodec);
        }
        Ok(Commit {
            did: String::from(did),
            rev,
            data,
            prev,
            sig: Vec::from(sig),
        })
    }

    fn write(&self, out: &mut Vec<u8>, signed: bool) {
        let mut rev = [0u8; Tid::LEN];
        rev.copy_from_slice(&self.rev.to_bytes());
        let mut e = Encoder::new(out);
        e.map(if signed { 6 } else { 5 });
        e.text("did").text(&self.did);
        // A TID is always ASCII.
        e.text("rev")
            .text(core::str::from_utf8(&rev).unwrap_or_default());
        if signed {
            e.text("sig").bytes(&self.sig);
        }
        e.text("data").cid(&self.data);
        e.text("prev").cid_or_null(self.prev.as_ref());
        e.text("version").int(VERSION);
    }

    /// Appends the signed commit's encoding to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) {
        self.write(out, true);
    }

    /// Appends the encoding of the commit without its signature to `out`.
    /// These are the bytes that get signed.
    pub fn encode_unsigned(&self, out: &mut Vec<u8>) {
        self.write(out, false);
    }

    /// Builds and signs a commit.
    pub fn sign(did: &str, rev: Tid, data: Cid, prev: Option<Cid>, key: &SigningKey) -> Commit {
        let mut commit = Commit {
            did: String::from(did),
            rev,
            data,
            prev,
            sig: Vec::new(),
        };
        let mut unsigned = Vec::new();
        commit.encode_unsigned(&mut unsigned);
        commit.sig = key.sign(&unsigned).to_vec();
        commit
    }

    /// Checks the signature against `key`, which should come from the
    /// account's DID document.
    pub fn verify(&self, key: &PublicKey) -> Result<(), BadSignature> {
        let mut unsigned = Vec::new();
        self.encode_unsigned(&mut unsigned);
        key.verify(&unsigned, &self.sig)
    }
}
