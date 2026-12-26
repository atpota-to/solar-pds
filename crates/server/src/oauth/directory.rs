//! Where the document of a DID is read, and who says so.
//!
//! Nearly every address this server asks was chosen by a stranger, and those are asked
//! only at public names: see [`Outside`]. The address of the PLC directory is the one
//! that was not. The owner may give another than the usual one, on this machine too,
//! and then the way there has to be open.
//!
//! It is open to that alone. What was given is told apart by where it comes from and
//! not by how it reads: a [`Document`] says that its address was given only if this
//! file put it together, from what the owner wrote and the 24 letters of a DID. An
//! address that comes from anybody else and reads the same, as that of an app or of a
//! server that a DID names, is still a stranger's.
//!
//! [`Outside`]: super::Outside

use crate::identity::web_address;
use crate::plc_directory::{DEFAULT, checked};

/// The PLC directory that this server asks for the documents of DIDs.
pub(crate) struct Directory {
    /// Its address, with no `/` at the end.
    base: String,
    /// Whether the owner gave it, and it is not the usual one.
    is_given: bool,
}

/// Where the document of a DID is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Document {
    /// Its address.
    url: String,
    /// Whether it is at a directory whose address the owner gave.
    is_given: bool,
}

impl Document {
    /// Its address.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// Whether it is at a directory whose address the owner gave. If not, it is asked
    /// for as anything is that a stranger names.
    pub(crate) fn is_given(&self) -> bool {
        self.is_given
    }
}

impl Directory {
    /// The usual one, which is on the internet and is asked like all that is there.
    pub(crate) fn usual() -> Directory {
        Directory {
            base: DEFAULT.to_owned(),
            is_given: false,
        }
    }

    /// The one at an address that the owner gives: `https://` and a host, or `http://`
    /// and this machine, perhaps a port, and nothing more. The usual one stays the usual
    /// one, whoever names it.
    pub(crate) fn given(url: &str) -> Result<Directory, String> {
        crate::respond::check_address("a PLC directory", url)?;
        let base = url.trim_end_matches('/');
        Ok(Directory {
            base: base.to_owned(),
            is_given: base != DEFAULT,
        })
    }

    /// Its address, for whoever asks it for operations.
    pub(crate) fn base(&self) -> &str {
        &self.base
    }

    /// Where the document of a DID is. Only the two kinds atproto has, and of the
    /// second only those that are a domain and nothing more, as atproto has it.
    pub(crate) fn document(&self, did: &str) -> Option<Document> {
        if did.starts_with("did:web:") {
            // Whoever has the DID chose this one, also where it names the directory.
            return web_address(did).map(|url| Document {
                url,
                is_given: false,
            });
        }
        let did = checked(did).ok()?;
        Some(Document {
            url: format!("{}/{did}", self.base),
            is_given: self.is_given,
        })
    }

    /// Whether an address reads as one of the directory's, by which it is counted whose
    /// turns it takes. It does not say that the way there is open.
    pub(crate) fn has(&self, url: &str) -> bool {
        url.strip_prefix(self.base.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
    }
}

#[cfg(test)]
#[path = "directory_tests.rs"]
mod tests;
