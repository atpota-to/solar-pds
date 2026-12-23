//! Taking in an archive of a repo in a space, as a move does.
//!
//! The records are written under a number that is no repo's (see `rows`), a
//! few hundred in each transaction, over a connection of their own. One short
//! transaction then sees that the repo has not been written to meanwhile, and
//! points it at them.
//!
//! The body is not here yet.

use super::{SpaceCommitted, SpaceError};
use crate::{Account, Store};
use solarpds_syntax::SpaceRef;
use std::io::Read;

impl Store {
    /// Takes in an archive of the account's repo in a space, in the place of
    /// what the repo has. Its revision then is later than the archive's, than
    /// the one it had here and than the clock, so that nobody who followed
    /// either of them misses it.
    ///
    /// The archive's own revision and digest are kept until the repo is first
    /// written to here: by them a move that is run again sees whether anything
    /// has been written where it came from.
    pub fn space_import_repo(
        &mut self,
        account: &Account,
        space: SpaceRef<'_>,
        input: &mut dyn Read,
        now_micros: u64,
    ) -> Result<SpaceCommitted, SpaceError> {
        let _ = (account, space, input, now_micros);
        Err(SpaceError::NoSpace)
    }
}
