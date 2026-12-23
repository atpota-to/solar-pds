//! Whether what is kept of a repo in a space is whole.
//!
//! The body is not here yet.

use super::SpaceHead;
use crate::{Error, Store};

impl Store {
    /// Works out a repo's digest again from its records, each hashed anew, and
    /// says what does not agree with what is kept, in words; nothing if all
    /// does.
    pub fn space_check(&self, head: &SpaceHead) -> Result<Vec<String>, Error> {
        let _ = head;
        Ok(Vec::new())
    }
}
