//! A repo's log of operations: what each commit changed, so that somebody who
//! has the repo as it was can be told the difference.
//!
//! It is kept short. What has been let go is behind `space_repo.floor`, the
//! highest revision any of it had. A commit's operations share a revision and
//! may have been parted, so the log is whole only after that revision: to
//! somebody whose last operation comes before the end of it, by revision and
//! then by position, the log is no use, and the repo has to be read again.

use super::repo::MAX_SPACE_WRITES;
use crate::{Error, rev_column};
use rusqlite::Transaction;
use solarpds_drisl::Cid;

/// The most operations a repo's log keeps once it has been let grow past it.
const KEEP_OPS: i64 = 4_096;

/// How long one is kept, in microseconds: thirty days.
const KEEP_OPS_MICROS: u64 = 30 * 24 * 60 * 60 * 1_000_000;

/// How many old operations a commit lets go besides as many as it adds.
/// Trimming a little at a time keeps every commit's cost bounded, however
/// long the log was left.
const TRIM_PER_COMMIT: i64 = 64;

/// An operation of a commit that is being made: the record's path, its CID
/// now and its CID before.
pub(super) type NewOp<'a> = (&'a str, Option<Cid>, Option<Cid>);

/// Writes a commit's operations, and lets old ones go. `had` is how many the
/// log had; returns how many it has now, and the highest revision let go, if
/// any was.
pub(super) fn append(
    tx: &Transaction<'_>,
    rows: i64,
    rev: i64,
    ops: &[NewOp<'_>],
    had: i64,
    now_micros: u64,
) -> Result<(i64, Option<i64>), Error> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO space_op (repo, rev, idx, path, cid, prev) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    let mut added = 0i64;
    for (path, cid, prev) in ops {
        insert.execute((
            rows,
            rev,
            added,
            path,
            cid.as_ref().map(|cid| cid.as_bytes().as_slice()),
            prev.as_ref().map(|cid| cid.as_bytes().as_slice()),
        ))?;
        added += 1;
    }

    let beyond = had.saturating_add(added).saturating_sub(KEEP_OPS);
    let mut trimmed = 0i64;
    let mut last = None;
    {
        let mut stmt = tx.prepare_cached(
            "SELECT rev, idx FROM space_op WHERE repo = ?1 AND rev < ?2 ORDER BY rev, idx LIMIT ?3",
        )?;
        let mut oldest = stmt.query((rows, rev, added.saturating_add(TRIM_PER_COMMIT)))?;
        while let Some(row) = oldest.next()? {
            let of: i64 = row.get(0)?;
            let age = now_micros.saturating_sub(rev_column(of)?.timestamp_micros());
            if trimmed >= beyond && age <= KEEP_OPS_MICROS {
                break;
            }
            trimmed += 1;
            last = Some((of, row.get::<_, i64>(1)?));
        }
    }
    if let Some((of, idx)) = last {
        tx.prepare_cached("DELETE FROM space_op WHERE repo = ?1 AND (rev, idx) <= (?2, ?3)")?
            .execute((rows, of, idx))?;
    }
    Ok((
        had.saturating_add(added).saturating_sub(trimmed).max(0),
        last.map(|(of, _)| of),
    ))
}

// The log is let grow past its bound by no more than one commit.
const _: () = assert!((MAX_SPACE_WRITES as i64) < KEEP_OPS);
