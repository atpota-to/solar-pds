//! Which records in spaces name which blobs, and the hold on each blob that
//! any of them does.
//!
//! `space_record_blob` has a row for each record and blob, by the number the
//! record's rows go by; `blob_hold` has one for the blob, for the account as a
//! whole. The hold is what keeps the blob from being let go as unused, and it
//! goes with the last row that names the blob, a row of a number waiting to be
//! cleared included.

use super::MODULE;
use crate::Error;
use rusqlite::{OptionalExtension, Transaction};
use solarpds_drisl::Cid;
use solarpds_repo::{BlobRef, blob_refs};
use std::collections::BTreeSet;

/// Makes the rows of one record what the record now says: `None` when it is
/// no longer there. Blobs newly named are held at once. Those no longer named
/// go into `gone`, for [`let_go`] once every record of the commit has its rows,
/// since another of them may name the blob.
pub(super) fn set(
    tx: &Transaction<'_>,
    account: i64,
    rows: i64,
    path: &str,
    record: Option<&[u8]>,
    gone: &mut BTreeSet<Cid>,
) -> Result<(), Error> {
    let mut named: Vec<BlobRef> = Vec::new();
    for found in record
        .map(blob_refs)
        .and_then(Result::ok)
        .unwrap_or_default()
    {
        if !named.iter().any(|other| other.cid == found.cid) {
            named.push(found);
        }
    }
    let mut before: Vec<Cid> = Vec::new();
    {
        let mut stmt =
            tx.prepare_cached("SELECT cid FROM space_record_blob WHERE repo = ?1 AND path = ?2")?;
        let mut found = stmt.query((rows, path))?;
        while let Some(row) = found.next()? {
            before.push(crate::cid_column(
                row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?,
            )?);
        }
    }
    for cid in before {
        if !named.iter().any(|found| found.cid == cid) {
            tx.prepare_cached(
                "DELETE FROM space_record_blob WHERE repo = ?1 AND cid = ?2 AND path = ?3",
            )?
            .execute((rows, cid.as_bytes().as_slice(), path))?;
            gone.insert(cid);
        }
    }
    for found in &named {
        note(tx, account, rows, path, found)?;
    }
    Ok(())
}

/// Notes that a record names a blob, and holds the blob. Two records may say
/// different things of a blob that is not here yet, as after an import, and
/// both may be wrong: the first is what it is held as, and that is only gone by
/// if whoever brings the blob does not say what it is.
pub(super) fn note(
    tx: &Transaction<'_>,
    account: i64,
    rows: i64,
    path: &str,
    found: &BlobRef,
) -> Result<(), Error> {
    let cid = found.cid.as_bytes().as_slice();
    tx.prepare_cached(
        "INSERT INTO space_record_blob (repo, cid, path, mime, size) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT DO UPDATE SET mime = excluded.mime, size = excluded.size
         WHERE mime != excluded.mime OR size IS NOT excluded.size",
    )?
    .execute((rows, cid, path, &found.mime, found.size))?;
    tx.prepare_cached(
        "INSERT INTO blob_hold (account, cid, module, mime, size) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT DO UPDATE SET size = excluded.size
         WHERE size IS NULL AND excluded.size IS NOT NULL",
    )?
    .execute((account, cid, MODULE.0, &found.mime, found.size))?;
    Ok(())
}

/// About how many bytes the rows for one such name take, their indexes
/// included, so that an import can count them against what it was sent.
pub(super) fn row_len(path: &str, found: &BlobRef) -> u64 {
    let link = 2 * path.len() + Cid::LEN + found.mime.len();
    let hold = Cid::LEN + found.mime.len();
    (link + hold + 16) as u64
}

/// Ends the hold on each of these blobs that no record in any of the
/// account's repos in spaces names any more. `rows` is where to look first:
/// where they were named until now.
///
/// The blob itself stays until the clearing of unused blobs comes by, as when
/// its last public record goes.
pub(super) fn let_go(
    tx: &Transaction<'_>,
    account: i64,
    rows: i64,
    gone: &BTreeSet<Cid>,
) -> Result<(), Error> {
    for cid in gone {
        let cid = cid.as_bytes().as_slice();
        // Each number is one step down an index, so this is quick even for an
        // account in a thousand spaces.
        let named = tx
            .prepare_cached(
                "SELECT 1 FROM (
                   SELECT ?1 AS rows
                   UNION ALL SELECT rows FROM space_repo WHERE account = ?2
                   UNION ALL SELECT rows FROM space_spare WHERE account = ?2) n
                 WHERE EXISTS (SELECT 1 FROM space_record_blob b WHERE b.repo = n.rows AND b.cid = ?3)
                 LIMIT 1",
            )?
            .query_row((rows, account, cid), |_| Ok(()))
            .optional()?;
        if named.is_none() {
            tx.prepare_cached(
                "DELETE FROM blob_hold WHERE account = ?1 AND cid = ?2 AND module = ?3",
            )?
            .execute((account, cid, MODULE.0))?;
        }
    }
    Ok(())
}
