//! One repo in a space (B1).
use super::{SpaceCommitted, SpaceError, SpaceWrite};
use crate::Account;
use rusqlite::Transaction;
use solarpds_syntax::SpaceRef;

/// Writes to a repo inside the caller's transaction, which holds the write
/// lock. The authority's half uses it for the records the policy and the
/// members are published as.
pub(super) fn commit_in(
    tx: &Transaction<'_>,
    account: &Account,
    space: SpaceRef<'_>,
    writes: &[SpaceWrite<'_>],
    now_micros: u64,
) -> Result<Option<SpaceCommitted>, SpaceError> {
    let _ = (tx, account, space, writes, now_micros);
    Ok(None)
}
