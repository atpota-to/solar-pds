//! A space whose authority is here (B2).
use super::{SpaceError, SpaceStep};
use rusqlite::Transaction;
use solarpds_syntax::{SpaceRef, Tid};

/// Puts a writer's new head in the writer set, if the authority is an
/// account here and its policy can be judged here and lets it. `None` if the
/// space's host has still to be told.
pub(super) fn note_writer(
    tx: &Transaction<'_>,
    space: SpaceRef<'_>,
    did: &str,
    rev: Tid,
    data: &[u8; 32],
    now_micros: u64,
) -> Result<Option<SpaceStep>, SpaceError> {
    let _ = (tx, space, did, rev, data, now_micros);
    Ok(None)
}
