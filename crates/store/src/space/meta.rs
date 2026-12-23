//! A space's own half as an archive, for a move: its policy, its members and
//! its writers.
//!
//! The bodies are not here yet.

use super::{Changed, Hosted, SpaceError};
use crate::{Account, Store};
use solarpds_syntax::SpaceRef;

impl Store {
    /// A space's policy, members and writers as an archive.
    pub fn space_meta_export(&self, space: &Hosted) -> Result<Vec<u8>, SpaceError> {
        let _ = space;
        Err(SpaceError::NoSpace)
    }

    /// Takes one in, making the space the account's here. Its revision then is
    /// later than any in the archive, than the one it had here and than the
    /// clock. Services that asked to be told stay as they are.
    pub fn space_meta_import(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        archive: &[u8],
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (account, space, archive, now_micros);
        Err(SpaceError::NoSpace)
    }

    /// Lets go of the authority's half of every space the account is the
    /// authority of, once it has moved away: what hangs on `space.host`, and
    /// the word that others' repos here have been told of, since their new host
    /// has heard nothing.
    pub fn spaces_left(&self, account: &Account, now_micros: u64) -> Result<(), SpaceError> {
        let _ = (account, now_micros);
        Ok(())
    }
}
