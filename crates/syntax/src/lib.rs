//! Identifier syntax for atproto: DIDs, handles, NSIDs, record keys, TIDs,
//! repo paths, and the names of spaces and of records in them.
//!
//! Every type here is a checked view over a string the caller already holds.
//! Nothing allocates, and nothing needs an operating system.
//!
//! The rules come from the atproto specifications at
//! <https://atproto.com/specs/atp> and are tested against the official
//! interop files in `tests/vectors/atproto-interop-tests/syntax`. The names of
//! spaces are held to what the reference makes of them, in
//! `tests/vectors/spaces/uris.json`.
//!
//! [`is_unseen`] is for text that is no identifier and is shown to somebody.
//!
//! Not covered here, because the base server never parses them: `at://` URIs,
//! datetimes, language tags, generic URIs and the loose `cid` string format.
//! Those belong with Lexicon validation.
#![no_std]

mod space;
mod tid;

pub use space::{MAX_SPACE_REF_LEN, SpaceRef, space_record_uri};
pub use tid::Tid;

use core::fmt;

/// Whether a character is not seen itself, or changes how those after it are shown: a control
/// character, which a terminal can take for a command, one that ends a line in another way,
/// one that is drawn as nothing, or one that turns text around. With one of them a name or an
/// address can look like another.
pub fn is_unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// Why a string is not a valid identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxError {
    /// The string, or one of its segments, is empty.
    Empty,
    /// The string, or one of its segments, is longer than the spec allows.
    TooLong,
    /// A character outside the allowed set.
    InvalidCharacter,
    /// The characters are allowed but the arrangement is not: a missing
    /// prefix, too few segments, a hyphen at the edge of a segment.
    InvalidStructure,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SyntaxError::Empty => "empty identifier or segment",
            SyntaxError::TooLong => "identifier or segment too long",
            SyntaxError::InvalidCharacter => "character not allowed",
            SyntaxError::InvalidStructure => "identifier is not well formed",
        })
    }
}

impl core::error::Error for SyntaxError {}

/// The longest DID atproto accepts, in bytes.
pub const MAX_DID_LEN: usize = 2048;
/// The longest handle, in bytes.
pub const MAX_HANDLE_LEN: usize = 253;
/// The longest NSID, in bytes.
pub const MAX_NSID_LEN: usize = 317;
/// The longest record key, in bytes.
pub const MAX_RECORD_KEY_LEN: usize = 512;

const MAX_SEGMENT_LEN: usize = 63;

/// One dot-separated segment of a hostname: 1 to 63 letters, digits or
/// hyphens, with no hyphen at either end.
fn check_host_segment(seg: &[u8]) -> Result<(), SyntaxError> {
    let (Some(first), Some(last)) = (seg.first(), seg.last()) else {
        return Err(SyntaxError::Empty);
    };
    if seg.len() > MAX_SEGMENT_LEN {
        return Err(SyntaxError::TooLong);
    }
    if !seg.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-') {
        return Err(SyntaxError::InvalidCharacter);
    }
    if *first == b'-' || *last == b'-' {
        return Err(SyntaxError::InvalidStructure);
    }
    Ok(())
}

/// A decentralised identifier, such as `did:plc:ewvi7nxzyoun6zhxrhs64oiz`.
///
/// This checks the general DID syntax atproto uses. It does not check that the
/// method is one atproto supports, and it does not validate percent encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Did<'a>(&'a str);

impl<'a> Did<'a> {
    /// Checks `s` and wraps it.
    pub fn new(s: &'a str) -> Result<Self, SyntaxError> {
        let b = s.as_bytes();
        if b.len() > MAX_DID_LEN {
            return Err(SyntaxError::TooLong);
        }
        let Some(rest) = b.strip_prefix(b"did:") else {
            return Err(SyntaxError::InvalidStructure);
        };
        let Some(colon) = rest.iter().position(|c| *c == b':') else {
            return Err(SyntaxError::InvalidStructure);
        };
        let (method, id) = rest.split_at(colon);
        let id = id.get(1..).unwrap_or_default();
        if method.is_empty() || id.is_empty() {
            return Err(SyntaxError::Empty);
        }
        if !method.iter().all(u8::is_ascii_lowercase) {
            return Err(SyntaxError::InvalidCharacter);
        }
        if !id
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'%' | b'-'))
        {
            return Err(SyntaxError::InvalidCharacter);
        }
        if matches!(id.last(), Some(b':' | b'%')) {
            return Err(SyntaxError::InvalidStructure);
        }
        Ok(Did(s))
    }

    /// The whole DID.
    pub fn as_str(&self) -> &'a str {
        self.0
    }

    /// The method name: `plc` in `did:plc:abc`.
    pub fn method(&self) -> &'a str {
        let rest = self.0.get(4..).unwrap_or_default();
        rest.split(':').next().unwrap_or_default()
    }
}

/// A handle: a hostname with at least two segments, such as `alice.example.com`.
///
/// Handles are not case-sensitive. This type keeps the string as given;
/// [`Handle::is_normalized`] says whether it is already lowercase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Handle<'a>(&'a str);

impl<'a> Handle<'a> {
    /// Checks `s` and wraps it.
    pub fn new(s: &'a str) -> Result<Self, SyntaxError> {
        let b = s.as_bytes();
        if b.is_empty() {
            return Err(SyntaxError::Empty);
        }
        if b.len() > MAX_HANDLE_LEN {
            return Err(SyntaxError::TooLong);
        }
        let mut segments = 0usize;
        let mut last: &[u8] = &[];
        for seg in b.split(|c| *c == b'.') {
            check_host_segment(seg)?;
            segments += 1;
            last = seg;
        }
        if segments < 2 {
            return Err(SyntaxError::InvalidStructure);
        }
        // The top-level domain cannot start with a digit. That is what keeps
        // IPv4 addresses out.
        if !last.first().is_some_and(u8::is_ascii_alphabetic) {
            return Err(SyntaxError::InvalidStructure);
        }
        Ok(Handle(s))
    }

    /// The handle as given.
    pub fn as_str(&self) -> &'a str {
        self.0
    }

    /// Whether the handle is already in its normal form, which is lowercase.
    pub fn is_normalized(&self) -> bool {
        !self.0.bytes().any(|c| c.is_ascii_uppercase())
    }
}

/// A namespaced identifier, such as `app.bsky.feed.post`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Nsid<'a>(&'a str);

impl<'a> Nsid<'a> {
    /// Checks `s` and wraps it.
    pub fn new(s: &'a str) -> Result<Self, SyntaxError> {
        let b = s.as_bytes();
        if b.is_empty() {
            return Err(SyntaxError::Empty);
        }
        if b.len() > MAX_NSID_LEN {
            return Err(SyntaxError::TooLong);
        }
        let Some(dot) = b.iter().rposition(|c| *c == b'.') else {
            return Err(SyntaxError::InvalidStructure);
        };
        let (authority, name) = b.split_at(dot);
        let name = name.get(1..).unwrap_or_default();

        // The name: letters and digits only, starting with a letter.
        let Some(first) = name.first() else {
            return Err(SyntaxError::Empty);
        };
        if name.len() > MAX_SEGMENT_LEN {
            return Err(SyntaxError::TooLong);
        }
        if !name.iter().all(u8::is_ascii_alphanumeric) {
            return Err(SyntaxError::InvalidCharacter);
        }
        if !first.is_ascii_alphabetic() {
            return Err(SyntaxError::InvalidStructure);
        }

        // The authority: a hostname in reverse order, so the first segment is
        // the top-level domain and cannot start with a digit.
        //
        // The spec text also caps the authority at 253 bytes. The official
        // vectors list a 283-byte authority as valid, and the TypeScript and
        // Go implementations only check the overall 317. We follow the
        // vectors, so we never refuse a collection the reference accepts.
        let mut segments = 0usize;
        for seg in authority.split(|c| *c == b'.') {
            check_host_segment(seg)?;
            if segments == 0 && !seg.first().is_some_and(u8::is_ascii_alphabetic) {
                return Err(SyntaxError::InvalidStructure);
            }
            segments += 1;
        }
        if segments < 2 {
            return Err(SyntaxError::InvalidStructure);
        }
        Ok(Nsid(s))
    }

    /// The whole NSID.
    pub fn as_str(&self) -> &'a str {
        self.0
    }

    /// The domain authority: `app.bsky.feed` in `app.bsky.feed.post`.
    pub fn authority(&self) -> &'a str {
        self.0.rsplit_once('.').map(|(a, _)| a).unwrap_or_default()
    }

    /// The name: `post` in `app.bsky.feed.post`.
    pub fn name(&self) -> &'a str {
        self.0.rsplit_once('.').map(|(_, n)| n).unwrap_or_default()
    }
}

/// A record key, such as `3jzfcijpj2z2a` or `self`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordKey<'a>(&'a str);

impl<'a> RecordKey<'a> {
    /// Checks `s` and wraps it.
    pub fn new(s: &'a str) -> Result<Self, SyntaxError> {
        let b = s.as_bytes();
        if b.is_empty() {
            return Err(SyntaxError::Empty);
        }
        if b.len() > MAX_RECORD_KEY_LEN {
            return Err(SyntaxError::TooLong);
        }
        if !b
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b':' | b'~'))
        {
            return Err(SyntaxError::InvalidCharacter);
        }
        if s == "." || s == ".." {
            return Err(SyntaxError::InvalidStructure);
        }
        Ok(RecordKey(s))
    }

    /// The record key.
    pub fn as_str(&self) -> &'a str {
        self.0
    }
}

/// Either a DID or a handle: what the `repo` parameter of many calls accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AtIdentifier<'a> {
    /// A DID.
    Did(Did<'a>),
    /// A handle.
    Handle(Handle<'a>),
}

impl<'a> AtIdentifier<'a> {
    /// Checks `s` as a DID if it starts with `did:`, and as a handle otherwise.
    pub fn new(s: &'a str) -> Result<Self, SyntaxError> {
        if s.starts_with("did:") {
            Did::new(s).map(AtIdentifier::Did)
        } else {
            Handle::new(s).map(AtIdentifier::Handle)
        }
    }

    /// The identifier as given.
    pub fn as_str(&self) -> &'a str {
        match self {
            AtIdentifier::Did(d) => d.as_str(),
            AtIdentifier::Handle(h) => h.as_str(),
        }
    }
}

/// A path inside a repo: `<collection>/<record key>`. This is the string the
/// repo tree is keyed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoPath<'a> {
    path: &'a str,
    slash: usize,
}

impl<'a> RepoPath<'a> {
    /// Checks `s` and wraps it.
    pub fn new(s: &'a str) -> Result<Self, SyntaxError> {
        let Some((collection, rkey)) = s.split_once('/') else {
            return Err(SyntaxError::InvalidStructure);
        };
        Nsid::new(collection)?;
        RecordKey::new(rkey)?;
        Ok(RepoPath {
            path: s,
            slash: collection.len(),
        })
    }

    /// The whole path.
    pub fn as_str(&self) -> &'a str {
        self.path
    }

    /// The collection, an NSID.
    pub fn collection(&self) -> &'a str {
        self.path.get(..self.slash).unwrap_or_default()
    }

    /// The record key.
    pub fn rkey(&self) -> &'a str {
        self.path.get(self.slash + 1..).unwrap_or_default()
    }
}

macro_rules! display_as_str {
    ($($t:ident),*) => {$(
        impl fmt::Display for $t<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    )*};
}
display_as_str!(Did, Handle, Nsid, RecordKey, AtIdentifier, RepoPath);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_sees_is_known_and_what_people_write_is_let_be() {
        // Ends a line, drives a terminal, ends a line in another way, turns the text around,
        // is drawn as nothing, and a tag that no eye finds.
        for c in "\n\u{1b}\u{9b}\u{2028}\u{202e}\u{2066}\u{200b}\u{feff}\u{3164}\u{e0041}".chars() {
            assert!(is_unseen(c), "{c:?}");
        }
        for c in "a \u{e9}\u{5d0}\u{627}\u{65e5}\u{1f600}".chars() {
            assert!(!is_unseen(c), "{c:?}");
        }
    }

    #[test]
    fn did_parts() {
        let d = Did::new("did:plc:ewvi7nxzyoun6zhxrhs64oiz").unwrap();
        assert_eq!(d.method(), "plc");
        assert_eq!(Did::new("did:web:example.com").unwrap().method(), "web");
        assert_eq!(Did::new("did::abc"), Err(SyntaxError::Empty));
        assert_eq!(Did::new("did:plc:"), Err(SyntaxError::Empty));
    }

    #[test]
    fn nsid_parts() {
        let n = Nsid::new("app.bsky.feed.post").unwrap();
        assert_eq!(n.authority(), "app.bsky.feed");
        assert_eq!(n.name(), "post");
    }

    #[test]
    fn record_key_edges() {
        // The interop file cannot express this one: its loader treats a
        // leading '#' as a comment.
        assert_eq!(RecordKey::new("#extra"), Err(SyntaxError::InvalidCharacter));
        assert_eq!(RecordKey::new(""), Err(SyntaxError::Empty));
    }

    #[test]
    fn repo_path_parts() {
        let p = RepoPath::new("app.bsky.feed.post/3jzfcijpj2z2a").unwrap();
        assert_eq!(p.collection(), "app.bsky.feed.post");
        assert_eq!(p.rkey(), "3jzfcijpj2z2a");
        assert!(RepoPath::new("app.bsky.feed.post").is_err());
        assert!(RepoPath::new("app.bsky.feed.post/").is_err());
        assert!(RepoPath::new("/self").is_err());
        assert!(RepoPath::new("app.bsky.feed.post/a/b").is_err());
        assert!(RepoPath::new("app.bsky.feed.post/..").is_err());
    }

    #[test]
    fn handle_normal_form() {
        assert!(Handle::new("alice.example.com").unwrap().is_normalized());
        assert!(!Handle::new("XX.LCS.MIT.EDU").unwrap().is_normalized());
    }
}
