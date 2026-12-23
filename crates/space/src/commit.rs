//! The commit of a repo in a space: which repo, at which revision, and the
//! digest of its set hash.
//!
//! The same five fields go out in three forms. In JSON they are
//! `com.atproto.space.defs#commit`. At the front of an archive they are its
//! metadata, with a `$type`. In the header a MAC covers they are a dictionary.
//! Whoever receives them compares the forms, so all of one answer's have to
//! come from the same commit.
//!
//! No commit is signed. A signature would go on proving who wrote the data
//! once it had leaked. A syncer is given a MAC instead, over the header, which
//! proves nothing to anyone else: see [`crate::MacRequest`].

use crate::fields::base64;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{Decoder, Encoder, Key, Value};
use solarpds_syntax::{Did, SpaceRef, Tid};

/// The version of the commits made and read here. There is no other.
pub const COMMIT_VERSION: i64 = 1;

/// The `$type` of the metadata of an archive of one repo in a space.
pub const REPO_ARCHIVE_TYPE: &str = "atproto-space-repo";

/// A commit, which is never signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Commit<'a> {
    /// Whose repo it is.
    pub repo: Did<'a>,
    /// The space the repo is in.
    pub space: SpaceRef<'a>,
    /// The revision. Each write makes a later one.
    pub rev: Tid,
    /// What [`crate::SetHash::data`] is at that revision.
    pub data: [u8; 32],
}

/// Why the metadata of an archive holds no commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitError {
    /// It is not a map in canonical DRISL.
    Malformed,
    /// Its `$type` is not [`REPO_ARCHIVE_TYPE`].
    Type,
    /// Its `ver` is not [`COMMIT_VERSION`].
    Version,
    /// This field is missing, or is not what it has to be.
    Field(&'static str),
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommitError::Malformed => f.write_str("The archive's metadata is not canonical DRISL."),
            CommitError::Type => f.write_str("The archive is not of a repo in a space."),
            CommitError::Version => {
                f.write_str("The archive's commit is of a version that is not known here.")
            }
            CommitError::Field(name) => write!(f, "The archive's commit has no valid \"{name}\"."),
        }
    }
}

impl core::error::Error for CommitError {}

impl<'a> Commit<'a> {
    /// As `com.atproto.space.defs#commit`, which is how a method answers it.
    pub fn json(&self) -> Value {
        let text = |s: &str| Value::Text(s.to_string());
        let fields = [
            ("ver", Value::Int(COMMIT_VERSION)),
            ("repo", text(self.repo.as_str())),
            ("space", text(self.space.as_str())),
            ("rev", text(&self.rev.to_string())),
            ("data", Value::Bytes(self.data.to_vec())),
        ];
        Value::Map(fields.map(|(k, v)| (Key::from(k), v)).into_iter().collect())
    }

    /// The metadata of an archive of the repo, in DRISL.
    pub fn star_meta(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(320);
        // DRISL has the shorter keys first, and those of one length by letter.
        Encoder::new(&mut out)
            .map(6)
            .text("rev")
            .text(&self.rev.to_string())
            .text("ver")
            .int(COMMIT_VERSION)
            .text("data")
            .bytes(&self.data)
            .text("repo")
            .text(self.repo.as_str())
            .text("$type")
            .text(REPO_ARCHIVE_TYPE)
            .text("space")
            .text(self.space.as_str());
        out
    }

    /// Reads the metadata of an archive of a repo. Fields that are not known
    /// are let through and forgotten, as the reference does.
    ///
    /// Nothing proves the commit is the repo's: whoever brings an archive
    /// brings the commit too. It says what the records have to come to.
    pub fn from_star_meta(meta: &'a [u8]) -> Result<Commit<'a>, CommitError> {
        let malformed = |_| CommitError::Malformed;
        let (mut kind, mut version) = (false, false);
        let (mut repo, mut space, mut rev, mut data) = (None, None, None, None);
        let mut all = Decoder::new(meta);
        for _ in 0..all.map_len().map_err(malformed)? {
            let key = all.text().map_err(malformed)?;
            // Each value is passed over whole, so that one of the wrong kind
            // is told from one that is not DRISL.
            let mut value = Decoder::new(all.skip().map_err(malformed)?);
            match key {
                "$type" => kind = value.text() == Ok(REPO_ARCHIVE_TYPE),
                "ver" => version = value.int() == Ok(COMMIT_VERSION),
                "repo" => repo = value.text().ok().and_then(|text| Did::new(text).ok()),
                "space" => space = value.text().ok().and_then(|text| SpaceRef::new(text).ok()),
                "rev" => rev = value.text().ok().and_then(|text| Tid::parse(text).ok()),
                "data" => data = value.bytes().ok().and_then(|bytes| bytes.try_into().ok()),
                _ => {}
            }
        }
        all.finish().map_err(malformed)?;
        if !kind {
            return Err(CommitError::Type);
        }
        if !version {
            return Err(CommitError::Version);
        }
        Ok(Commit {
            repo: repo.ok_or(CommitError::Field("repo"))?,
            space: space.ok_or(CommitError::Field("space"))?,
            rev: rev.ok_or(CommitError::Field("rev"))?,
            data: data.ok_or(CommitError::Field("data"))?,
        })
    }

    /// The value of the header `Atproto-Space-Commit`, in the normal form that
    /// a MAC covers.
    ///
    /// Nothing is escaped: neither a DID, a space's name nor a revision can
    /// hold a quote, a backslash or an end of a line.
    pub fn header(&self) -> String {
        let (repo, space, rev) = (self.repo, self.space, self.rev);
        let mut out = format!(
            "ver={COMMIT_VERSION}, repo=\"{repo}\", space=\"{space}\", rev=\"{rev}\", data=:"
        );
        base64(&self.data, &mut out);
        out.push(':');
        out
    }
}
