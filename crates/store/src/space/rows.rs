//! The numbers a repo's rows go by.
//!
//! Records, operations, blob links and the set hash are kept under a number
//! that is in `space_repo.rows` and is not the repo's own. To replace all of
//! them at once, others are written under a new number, and one short
//! transaction points the repo at it. The old ones are then nobody's, and are
//! cleared away a few hundred at a time, so that no transaction has to delete
//! a whole repo.
//!
//! A number that is no repo's is in `space_spare`: with the time it was last
//! seen at work while something is being written under it, and without one
//! when it is to be cleared. The blobs its records name stay held until its
//! links are gone.

use super::links;
use crate::session::micros;
use crate::{Account, Error, Store};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::Cid;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// How long rows may be written under a number with nobody seen at it before
/// it counts as left behind, in microseconds: an hour.
const DEAD_MICROS: u64 = 60 * 60 * 1_000_000;

/// The most bytes of records one round of clearing lets go: the pages of a
/// large record are each read to find the next.
const CLEAR_BYTES: i64 = 4 * 1024 * 1024;

/// How many rows are cleared in one transaction that is for nothing else.
const CLEAR_ROWS: i64 = 500;

/// The longest that whoever writes a great deal waits between two
/// transactions, for others to get in between: see [`let_others_in`].
const MAX_PAUSE: Duration = Duration::from_millis(200);

/// How many such transactions follow one another at most. What is left waits
/// for the next write to a space, or the next opening.
const CLEAR_ROUNDS: usize = 8;

/// A new number for rows of the account's. Something that takes longer than
/// one transaction has to call [`at_work`] in each of the next; all end with
/// [`take`] or [`leave`].
pub(super) fn begin(tx: &Transaction<'_>, account: i64, now_micros: u64) -> Result<i64, Error> {
    tx.prepare_cached("INSERT INTO space_spare (account, since) VALUES (?1, ?2)")?
        .execute((account, micros(now_micros)?))?;
    Ok(tx.last_insert_rowid())
}

/// Says that rows are still being written under a number. Says no if it has
/// been cleared away meanwhile, as after an hour of silence: what was written
/// under it is gone, and whoever was writing has to give up.
pub(super) fn at_work(tx: &Transaction<'_>, rows: i64, now_micros: u64) -> Result<bool, Error> {
    Ok(tx
        .prepare_cached("UPDATE space_spare SET since = ?2 WHERE rows = ?1 AND since IS NOT NULL")?
        .execute((rows, micros(now_micros)?))?
        != 0)
}

/// Makes a number a repo's own. The one the repo had, if it is another, is
/// left to be cleared. The caller writes `space_repo.rows`.
pub(super) fn take(
    tx: &Transaction<'_>,
    account: i64,
    old: Option<i64>,
    new: i64,
) -> Result<(), Error> {
    tx.prepare_cached("DELETE FROM space_spare WHERE rows = ?1")?
        .execute([new])?;
    if let Some(old) = old {
        leave(tx, account, old)?;
    }
    Ok(())
}

/// Leaves a number, and all that is under it, to be cleared.
pub(super) fn leave(tx: &Transaction<'_>, account: i64, rows: i64) -> Result<(), Error> {
    tx.prepare_cached(
        "INSERT INTO space_spare (rows, account, since) VALUES (?1, ?2, NULL)
         ON CONFLICT (rows) DO UPDATE SET since = NULL WHERE since IS NOT NULL",
    )?
    .execute((rows, account))?;
    Ok(())
}

/// Clears up to `most` rows that are nobody's. Returns whether there may be
/// more.
pub(super) fn clear_some(tx: &Transaction<'_>, now_micros: u64, most: i64) -> Result<bool, Error> {
    // A time ahead of the clock is from before the clock was put right.
    let found: Option<(i64, i64)> = tx
        .prepare_cached(
            "SELECT rows, account FROM space_spare
             WHERE since IS NULL OR since < ?1 OR since > ?2 LIMIT 1",
        )?
        .query_row(
            (
                micros(now_micros.saturating_sub(DEAD_MICROS))?,
                micros(now_micros.saturating_add(DEAD_MICROS))?,
            ),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((rows, account)) = found else {
        return Ok(false);
    };
    // From here on nobody may take it up again.
    leave(tx, account, rows)?;
    clear(tx, rows, account, most)?;
    Ok(true)
}

/// Clears up to `most` of the rows under a number that is left to be cleared, and the number
/// itself once there are none.
pub(super) fn clear(tx: &Transaction<'_>, rows: i64, account: i64, most: i64) -> Result<(), Error> {
    let mut left = most;
    let mut records = Vec::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT id, length(bytes) FROM space_record WHERE repo = ?1 ORDER BY path LIMIT ?2",
        )?;
        let mut found = stmt.query((rows, left))?;
        let mut bytes = 0i64;
        while let Some(row) = found.next()? {
            records.push(row.get::<_, i64>(0)?);
            left -= 1;
            bytes = bytes.saturating_add(row.get(1)?);
            if bytes >= CLEAR_BYTES {
                left = 0;
                break;
            }
        }
    }
    let mut delete = tx.prepare_cached("DELETE FROM space_record WHERE id = ?1")?;
    for id in records {
        delete.execute([id])?;
    }
    if left <= 0 {
        return Ok(());
    }

    let mut ops = Vec::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT rev, idx FROM space_op WHERE repo = ?1 ORDER BY rev, idx LIMIT ?2",
        )?;
        let mut found = stmt.query((rows, left))?;
        while let Some(row) = found.next()? {
            ops.push((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?));
            left -= 1;
        }
    }
    let mut delete =
        tx.prepare_cached("DELETE FROM space_op WHERE repo = ?1 AND rev = ?2 AND idx = ?3")?;
    for (rev, idx) in ops {
        delete.execute((rows, rev, idx))?;
    }
    if left <= 0 {
        return Ok(());
    }

    let mut named = Vec::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT cid, path FROM space_record_blob WHERE repo = ?1 ORDER BY cid, path LIMIT ?2",
        )?;
        let mut found = stmt.query((rows, left))?;
        while let Some(row) = found.next()? {
            let cid = crate::cid_column(row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?)?;
            named.push((cid, row.get::<_, String>(1)?));
            left -= 1;
        }
    }
    let mut gone: BTreeSet<Cid> = BTreeSet::new();
    let mut delete = tx.prepare_cached(
        "DELETE FROM space_record_blob WHERE repo = ?1 AND cid = ?2 AND path = ?3",
    )?;
    for (cid, path) in named {
        delete.execute((rows, cid.as_bytes().as_slice(), path))?;
        gone.insert(cid);
    }
    links::let_go(tx, account, rows, &gone)?;
    if left <= 0 {
        return Ok(());
    }

    tx.prepare_cached("DELETE FROM space_state WHERE repo = ?1")?
        .execute([rows])?;
    tx.prepare_cached("DELETE FROM space_spare WHERE rows = ?1")?
        .execute([rows])?;
    Ok(())
}

/// Waits as long as the last of many transactions took. Somebody else who
/// wants to write looks every so often whether the store is free, and does not
/// stand in a queue: without a pause they might find it taken for seconds on
/// end.
pub(crate) fn let_others_in(took: Duration) {
    std::thread::sleep(took.min(MAX_PAUSE));
}

impl Store {
    /// Leaves a number, and all that is under it, to be cleared, in a
    /// transaction of its own.
    pub(super) fn leave_rows(&self, account: &Account, rows: i64) -> Result<(), Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        leave(&tx, account.id, rows)?;
        tx.commit()?;
        Ok(())
    }

    /// Clears all that is nobody's, however much, with pauses for others. For
    /// something that has taken long already and has a connection to itself.
    pub(super) fn clear_all_spare_rows(&self, now_micros: u64) {
        loop {
            let began = Instant::now();
            if !matches!(self.clear_spare_once(now_micros), Ok(true)) {
                break;
            }
            let_others_in(began.elapsed());
        }
    }

    /// Clears what is nobody's, in transactions of their own, up to a bound.
    /// This is tidying: whatever goes wrong, or has no time now, waits for
    /// the next that does it.
    pub(crate) fn clear_spare_rows(&self, now_micros: u64) {
        for _ in 0..CLEAR_ROUNDS {
            if !matches!(self.clear_spare_once(now_micros), Ok(true)) {
                break;
            }
        }
    }

    /// One such transaction. Looks before it asks for the write lock, so that
    /// opening a store takes none when there is nothing to do.
    fn clear_spare_once(&self, now_micros: u64) -> Result<bool, Error> {
        let any = self
            .conn
            .prepare("SELECT 1 FROM space_spare LIMIT 1")?
            .exists([])?;
        if !any {
            return Ok(false);
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        let more = clear_some(&tx, now_micros, CLEAR_ROWS)?;
        tx.commit()?;
        Ok(more)
    }
}
