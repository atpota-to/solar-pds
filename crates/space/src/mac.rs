//! The MAC over what a server says of a repo in a space.
//!
//! Whoever wants one asks for it with `Accept-Signature` (RFC 9421), and gets
//! three headers with the answer: what is covered, `Signature-Input` and
//! `Signature`. There are two things a MAC can be over. For a method that
//! answers with a repo or with changes to it that is the commit, whose set hash
//! stands for all of the repo's records. For a record alone it is the name of
//! the record and the CID of what it holds.
//!
//! What was asked for is answered as it was asked: under the same label, with
//! the same parameters in the same order. That is also why a request is refused
//! that has anything in it which is not known here.
//!
//! The key is [`crate::KemKey::export`]'s. Nothing here holds or remembers it.
//!
//! The one who asked checks the MAC and then compares the header with the
//! answer's body, so both have to come from one look at the store.

use crate::fields::{Dictionary, base64};
use crate::kem::{hmac, uncompressed};
use alloc::format;
use alloc::string::{String, ToString};
use core::fmt;
use solarpds_drisl::Cid;
use solarpds_repo::PublicKey;
use solarpds_syntax::{Did, RepoPath, SpaceRef};

/// The only algorithm there is for a MAC here, by the name that HTTP signatures
/// have for it.
const ALGORITHM: &str = "hmac-sha256";

/// What a MAC is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// A repo's commit: `getLatestCommit`, `getRepo` and `listRepoOps`.
    Commit,
    /// One record: `getRecord`.
    Record,
}

impl Profile {
    /// The tag that such a MAC is asked for by. It is also the name of the
    /// header that is covered, in the small letters that signatures want.
    fn tag(self) -> &'static str {
        match self {
            Profile::Commit => "atproto-space-commit",
            Profile::Record => "atproto-space-record",
        }
    }

    /// The name of the header that is covered.
    pub fn header(self) -> &'static str {
        match self {
            Profile::Commit => "Atproto-Space-Commit",
            Profile::Record => "Atproto-Space-Record",
        }
    }
}

/// Why no MAC can be made for a request that asks for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacError {
    /// The header is not a dictionary as RFC 9651 has it.
    Malformed,
    /// It asks for more than one with the tag.
    Several,
    /// It wants something else covered than what is covered here.
    Covers,
    /// It has a parameter that is not known here.
    Parameter,
    /// It wants another algorithm.
    Algorithm,
    /// Its `keyid` is not a key on P-256 as a `did:key`.
    KeyShare,
}

impl fmt::Display for MacError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MacError::Malformed => "The Accept-Signature header is not well formed.",
            MacError::Several => "Accept-Signature asks for more than one MAC with the same tag.",
            MacError::Covers => {
                "Accept-Signature must ask for a MAC over the one header that this method has \
                 for it, as a structured field."
            }
            MacError::Parameter => {
                "Accept-Signature asks for a MAC with a parameter other than keyid, tag and alg."
            }
            MacError::Algorithm => "The algorithm of a MAC must be hmac-sha256.",
            MacError::KeyShare => "The keyid of a MAC must be a P-256 key as a did:key.",
        })
    }
}

impl core::error::Error for MacError {}

/// A MAC that was asked for.
#[derive(Debug, Clone)]
pub struct MacRequest {
    /// The key share of whoever asks, for [`crate::KemKey::export`]: a point on
    /// P-256, with both its coordinates.
    pub key_share: [u8; 65],
    /// What it is over.
    profile: Profile,
    /// The name that it was asked for under.
    label: String,
    /// What it covers and its parameters, in their normal form.
    params: String,
}

impl MacRequest {
    /// Finds the MAC of this profile that a request asks for, in the value of
    /// its `Accept-Signature`, with several lines joined by commas. `None` if it
    /// asks for none, which is not wrong in itself.
    ///
    /// Whatever else the header asks for is somebody else's, and is passed over
    /// as long as it reads.
    pub fn find(accept_signature: &str, profile: Profile) -> Result<Option<MacRequest>, MacError> {
        let asked = Dictionary::read(accept_signature).map_err(|_| MacError::Malformed)?;
        let mut asked = asked.tagged(profile.tag());
        let Some((label, list)) = asked.next() else {
            return Ok(None);
        };
        if asked.next().is_some() {
            return Err(MacError::Several);
        }
        if !list.covers(&format!("(\"{}\";sf)", profile.tag())) {
            return Err(MacError::Covers);
        }
        let known = |name| matches!(name, "keyid" | "tag" | "alg");
        if !list.params.names().all(known) {
            return Err(MacError::Parameter);
        }
        if list.params.get("alg").is_some() && list.params.text("alg") != Some(ALGORITHM) {
            return Err(MacError::Algorithm);
        }
        let key = list.params.text("keyid").map(PublicKey::from_did_key);
        let Some(Ok(PublicKey::P256(key))) = key else {
            return Err(MacError::KeyShare);
        };
        Ok(Some(MacRequest {
            key_share: uncompressed(&key).ok_or(MacError::KeyShare)?,
            profile,
            label: label.to_string(),
            params: list.normal(),
        }))
    }

    /// The headers that go with the answer. `mac_key` is what
    /// [`crate::KemKey::export`] gave for [`MacRequest::key_share`], and
    /// `covered` is [`crate::Commit::header`] or [`record_header`], whichever
    /// was asked for.
    pub fn answer(&self, mac_key: &[u8; 32], covered: String) -> MacHeaders {
        let (name, params) = (self.profile.tag(), &self.params);
        let base = format!("\"{name}\";sf: {covered}\n\"@signature-params\": {params}");
        let label = &self.label;
        let mut signature = format!("{label}=:");
        // There is always a MAC: HMAC takes a key of any length.
        base64(
            &hmac(mac_key, &[base.as_bytes()]).unwrap_or_default(),
            &mut signature,
        );
        signature.push(':');
        MacHeaders {
            covered: (self.profile.header(), covered),
            signature_input: format!("{label}={params}"),
            signature,
        }
    }
}

/// The value of the header `Atproto-Space-Record`, in the normal form that a
/// MAC covers: which record it is, and the CID of what it holds.
///
/// Nothing is escaped: none of the four can hold a quote, a backslash or an end
/// of a line.
pub fn record_header(space: SpaceRef<'_>, repo: Did<'_>, path: RepoPath<'_>, cid: &Cid) -> String {
    format!("uri=\"{space}/{repo}/{path}\", cid=\"{cid}\"")
}

/// The headers that a MAC goes out with.
#[derive(Debug, Clone)]
pub struct MacHeaders {
    /// The name and the value of the header that is covered.
    pub covered: (&'static str, String),
    /// The value of `Signature-Input`.
    pub signature_input: String,
    /// The value of `Signature`.
    pub signature: String,
}
