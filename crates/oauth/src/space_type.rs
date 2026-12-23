//! What a type of space is, as whoever has its name declares it.
//!
//! `space:com.example.album` lets an app read in albums, and write what
//! albums hold. What that is stands in the type's declaration, a lexicon
//! document in its publisher's repo, which is found as a permission set is:
//! see [`crate::include`]. Finding it is for the caller. This says which
//! declarations a list of scopes needs ([`needed`]), reads one that was found
//! ([`SpaceType::read`]) and writes its collections into the scopes that left
//! them open ([`declared`]).
//!
//! Only a scope that would let an app write is left open by naming none, so
//! no declaration is looked for on account of any other.

use crate::include::{lexicon, shown, text};
use crate::scope::{ListError, MAX_GRANTED_LEN, Scope, is_nsid};
use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::Value;
use solarpds_syntax::RecordKey;

/// The most the names of a type's collections may come to, in bytes, with
/// what goes between them in a scope.
const MAX_COLLECTIONS_LEN: usize = 8 * 1024;
/// How much of a type's title goes on the page, in characters and spaces. A
/// declaration should not have a longer one.
const MAX_TITLE: usize = 64;

/// Why a document does not declare a type of space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeError {
    /// It is not a lexicon document, or is the one for another name.
    WrongDocument,
    /// It is a lexicon document, but does not declare a type of space, or
    /// does it wrongly.
    NotAType,
    /// It lists more than this server takes from one type.
    TooLong,
}

impl fmt::Display for TypeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TypeError::WrongDocument => "the document is not the lexicon asked for",
            TypeError::NotAType => "the lexicon does not declare a type of space",
            TypeError::TooLong => "the type of space lists too many collections",
        })
    }
}

impl core::error::Error for TypeError {}

/// A type of space, as it is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceType {
    /// Its name.
    pub nsid: String,
    /// What its publisher calls it, if it says: text from a stranger, cut
    /// short and with nothing in it but what can be seen.
    pub title: Option<String>,
    /// The collections an app writes to in a space of this type, unless it
    /// says otherwise. They can be of any domain, and there may be none.
    collections: Box<[Box<str>]>,
}

impl SpaceType {
    /// Reads the type called `nsid` out of the record that holds its lexicon
    /// document. What the document says besides is passed over, but for the
    /// kind of key its spaces have. No permission depends on that, and the
    /// document is not a declaration without it.
    pub fn read(nsid: &str, document: &Value) -> Result<SpaceType, TypeError> {
        let main = lexicon(nsid, document).ok_or(TypeError::WrongDocument)?;
        let main = main
            .filter(|main| text(main, "type") == Some("space"))
            .ok_or(TypeError::NotAType)?;
        let has_key = text(main, "key").is_some_and(|key| {
            matches!(key, "any" | "nsid" | "tid")
                || key
                    .strip_prefix("literal:")
                    .is_some_and(|key| RecordKey::new(key).is_ok())
        });
        let Some(Value::Array(listed)) = main.get("collections").filter(|_| has_key) else {
            return Err(TypeError::NotAType);
        };
        let mut collections = Vec::new();
        let mut len = 0;
        for name in listed {
            let Value::Text(name) = name else {
                return Err(TypeError::NotAType);
            };
            if !is_nsid(name) {
                return Err(TypeError::NotAType);
            }
            len += "&collection=".len() + name.len();
            if len > MAX_COLLECTIONS_LEN {
                return Err(TypeError::TooLong);
            }
            collections.push(name.as_str().into());
        }
        Ok(SpaceType {
            nsid: nsid.into(),
            title: text(main, "title").and_then(|title| shown(title, MAX_TITLE)),
            collections: collections.into(),
        })
    }

    /// Whether it lists nothing an app could write.
    pub fn is_empty(&self) -> bool {
        self.collections.is_empty()
    }

    /// About how many bytes of memory it takes, for a cache to count.
    pub fn size(&self) -> usize {
        let title = self.title.as_ref().map_or(0, String::len);
        let names = self
            .collections
            .iter()
            .map(|name| name.len() + size_of::<Box<str>>());
        size_of::<SpaceType>() + self.nsid.len() + title + names.sum::<usize>()
    }
}

/// The types whose declarations have to be read before it can be said what
/// these lists of scopes give, each once. More than `most` is refused.
pub fn needed<'l>(
    lists: impl IntoIterator<Item = &'l str>,
    most: usize,
) -> Result<Vec<String>, ListError> {
    let mut types: Vec<String> = Vec::new();
    for scope in lists.into_iter().flat_map(|list| list.split(' ')) {
        if let Scope::Space(space) = Scope::parse(scope)
            && let Some(nsid) = space.undeclared()
            && !types.iter().any(|there| there == nsid)
        {
            if types.len() == most {
                return Err(ListError::TooLong);
            }
            types.push(nsid.into());
        }
    }
    Ok(types)
}

/// A list of scopes with the collections of these types written into each
/// scope that left them open. That one is then in its normal form, and every
/// other stays as it was, letter for letter.
///
/// A type that lists nothing leaves its scope as it is, which gives no leave
/// to write. So does one that is not among `types`.
pub fn declared(list: &str, types: &[impl AsRef<SpaceType>]) -> Result<String, ListError> {
    let mut out = String::new();
    for (at, scope) in list.split(' ').enumerate() {
        let written = match Scope::parse(scope) {
            Scope::Space(space) => space
                .undeclared()
                .and_then(|nsid| types.iter().map(AsRef::as_ref).find(|t| t.nsid == nsid))
                .filter(|known| !known.is_empty())
                .map(|known| {
                    let names = known.collections.iter();
                    space.with(names.map(|name| Cow::Borrowed(&**name)).collect())
                }),
            _ => None,
        };
        let scope = written.as_deref().unwrap_or(scope);
        if out.len() + 1 + scope.len() > MAX_GRANTED_LEN {
            return Err(ListError::TooLong);
        }
        if at > 0 {
            out.push(' ');
        }
        out.push_str(scope);
    }
    Ok(out)
}

impl AsRef<SpaceType> for SpaceType {
    fn as_ref(&self) -> &SpaceType {
        self
    }
}
