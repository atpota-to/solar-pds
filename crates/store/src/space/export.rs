//! A repo in a space as an archive, for whoever may read it and for a move.
//!
//! The body is not here yet.

use super::SpaceHead;
use crate::{Error, Store};
use std::io::Write;

impl Store {
    /// Writes a whole repo in a space as an archive, and says how many bytes
    /// it came to. `meta` is the archive's first part, which says whose repo it
    /// is and at which revision.
    ///
    /// All of it is read in one transaction. A large one is written over a
    /// connection of its own, so that nobody else waits for it.
    pub fn space_archive(
        &self,
        head: &SpaceHead,
        meta: &[u8],
        out: &mut dyn Write,
    ) -> Result<u64, Error> {
        let _ = (head, meta, out);
        Ok(0)
    }
}
