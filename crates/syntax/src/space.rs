//! What names a space, and a record in one.
//!
//! ```text
//! at:space/{authority}/{type}/{skey}
//! at:space/{authority}/{type}/{skey}/{repo}/{collection}/{rkey}
//! ```
//!
//! The authority and the repo are DIDs, never handles. The type and the
//! collection are NSIDs. The space's key has the rules of a record key. There
//! is no other number of parts, no slash at the end, no query, and nothing in
//! it is percent-decoded.
//!
//! There is one way to write each name, so two of them are the same space if
//! they are the same bytes. In particular nothing changes the case of
//! letters: `com.example.Group` and `com.example.group` are two types.
//!
//! A fragment, as in `…/{rkey}#/text`, points into a record and is not part of
//! its name. It is refused here. The string format `at-uri` allows it, in
//! `solarpds_lexicon`.

use crate::{Did, MAX_DID_LEN, MAX_NSID_LEN, MAX_RECORD_KEY_LEN};
use crate::{Nsid, RecordKey, RepoPath, SyntaxError};
use core::fmt;

/// What every name of a space, or of a record in one, starts with. In this
/// case only.
const PREFIX: &str = "at:space/";

/// The longest reference to a space, in bytes: 2,888. It follows from the
/// limits on the parts, so nothing has to check it.
pub const MAX_SPACE_REF_LEN: usize =
    PREFIX.len() + MAX_DID_LEN + 1 + MAX_NSID_LEN + 1 + MAX_RECORD_KEY_LEN;

/// A reference to a space, such as
/// `at:space/did:web:forum.example.com/com.example.group/general`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpaceRef<'a> {
    text: &'a str,
    authority: Did<'a>,
    kind: Nsid<'a>,
    skey: RecordKey<'a>,
}

impl<'a> SpaceRef<'a> {
    /// Checks `text` and wraps it. The name of a record in a space is not a
    /// reference to the space.
    pub fn new(text: &'a str) -> Result<Self, SyntaxError> {
        let parts = text.strip_prefix(PREFIX).and_then(|rest| {
            let (authority, rest) = rest.split_once('/')?;
            let (kind, skey) = rest.split_once('/')?;
            Some((authority, kind, skey))
        });
        let (authority, kind, skey) = parts.ok_or(SyntaxError::InvalidStructure)?;
        Ok(SpaceRef {
            text,
            authority: Did::new(authority)?,
            kind: Nsid::new(kind)?,
            // Another slash is a character that a key cannot have.
            skey: RecordKey::new(skey)?,
        })
    }

    /// The whole reference, which is also its normal form.
    pub fn as_str(&self) -> &'a str {
        self.text
    }

    /// The account whose space it is, and whose key signs for it.
    pub fn authority(&self) -> Did<'a> {
        self.authority
    }

    /// Its type, which says what the space is for.
    pub fn kind(&self) -> Nsid<'a> {
        self.kind
    }

    /// The key that tells it from the authority's other spaces of this type.
    pub fn skey(&self) -> RecordKey<'a> {
        self.skey
    }
}

impl fmt::Display for SpaceRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.text)
    }
}

/// Takes the name of a record in a space apart: the space, the DID whose repo
/// the record is in, and its path there. `None` if it is not one.
///
/// `format!("{space}/{repo}/{path}")` puts it together again, to the same
/// bytes.
pub fn space_record_uri(text: &str) -> Option<(SpaceRef<'_>, Did<'_>, RepoPath<'_>)> {
    // `at:space`, the authority, the type and the key come before the fourth
    // slash.
    let (at, _) = text.match_indices('/').nth(3)?;
    let (space, rest) = text.split_at_checked(at)?;
    let (repo, path) = rest.strip_prefix('/')?.split_once('/')?;
    Some((
        SpaceRef::new(space).ok()?,
        Did::new(repo).ok()?,
        RepoPath::new(path).ok()?,
    ))
}
