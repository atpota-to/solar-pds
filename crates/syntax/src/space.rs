//! References to spaces, and to records in them.

use crate::{Did, Nsid, RecordKey, RepoPath, SyntaxError};

/// `at:space/{authority}/{type}/{skey}`: a view over text the caller holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpaceRef<'a> {
    text: &'a str,
    authority: Did<'a>,
    kind: Nsid<'a>,
    skey: RecordKey<'a>,
}

impl<'a> SpaceRef<'a> {
    /// Checks it.
    pub fn new(text: &'a str) -> Result<Self, SyntaxError> {
        let rest = text.strip_prefix("at:space/").ok_or(SyntaxError::Empty)?;
        let (authority, rest) = rest.split_once('/').ok_or(SyntaxError::Empty)?;
        let (kind, skey) = rest.split_once('/').ok_or(SyntaxError::Empty)?;
        Ok(SpaceRef {
            text,
            authority: Did::new(authority)?,
            kind: Nsid::new(kind)?,
            skey: RecordKey::new(skey)?,
        })
    }
    /// As it was given.
    pub fn as_str(&self) -> &'a str {
        self.text
    }
    /// Whose it is.
    pub fn authority(&self) -> Did<'a> {
        self.authority
    }
    /// Its type.
    pub fn kind(&self) -> Nsid<'a> {
        self.kind
    }
    /// Its key.
    pub fn skey(&self) -> RecordKey<'a> {
        self.skey
    }
}

/// The space, the repo's DID and the path of a record in a space.
pub fn space_record_uri(text: &str) -> Option<(SpaceRef<'_>, Did<'_>, RepoPath<'_>)> {
    let mut slashes = text.bytes().enumerate().filter(|(_, b)| *b == b'/');
    let (at, _) = slashes.nth(3)?;
    let (space, rest) = text.split_at_checked(at)?;
    let (repo, path) = rest.get(1..)?.split_once('/')?;
    Some((
        SpaceRef::new(space).ok()?,
        Did::new(repo).ok()?,
        RepoPath::new(path).ok()?,
    ))
}
