//! A public repo whose revision lies in the future, brought back to the present.
//!
//! A revision never goes back, so once one was made with the clock ahead, all that
//! follow are ahead as well, until the time of that one has come. A relay that keeps
//! to the rules refuses each of them: Bluesky's takes none that is more than five
//! minutes ahead of its own clock, and does not remember those it refused. The last it
//! knows is from when the clock was right. So a revision by the clock is lower than
//! the ones here and higher than that one, and the relay takes it for the next.
//!
//! It is told so with a `#sync` event, which stands for the repo as it is now, whatever
//! came before. Whoever took the revisions from the future all the same, as some do
//! that read the firehose without a relay, takes nothing until that time has come. So
//! this is for a repo that is ahead, and no other is changed.

use crate::write::{CLOCK_ID, head_of, signed};
use crate::{Error, Store, WriteError, rev_column, rev_value};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use solarpds_repo::atproto_key;
use solarpds_syntax::Tid;

/// How far ahead of the clock a revision may be: what Bluesky's relay bears.
const BORNE: u64 = 5 * 60 * 1_000_000;

impl Store {
    /// The accounts active here whose repos have a revision that no relay takes yet by
    /// this time, and the times of those, in microseconds.
    pub fn repos_ahead(&self, now_micros: u64) -> Result<Vec<(String, u64)>, Error> {
        // A server asks once, at its start, and need not keep the statement.
        let mut stmt = self.conn.prepare(
            "SELECT did, rev FROM account WHERE rev > ?1 AND status IS NULL ORDER BY id",
        )?;
        let rows = stmt.query_map([borne(now_micros)], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.map(|row| {
            let (did, rev) = row?;
            Ok((did, rev_column(rev)?.timestamp_micros()))
        })
        .collect()
    }

    /// Gives an account's public repo a revision by the clock, which has to be right, if
    /// the one it has is ahead of it. Returns the old one and the new, or `None` if it was
    /// not ahead and nothing was changed. What is in the repo stays.
    ///
    /// What was written at a revision from the future counts as written at the new one, so
    /// that whoever asks for what is new since an earlier one is given it.
    ///
    /// Refused as a write is while the account takes none ([`Error::NoWrites`]).
    pub fn bring_back(&self, did: &str, now_micros: u64) -> Result<Option<(Tid, Tid)>, WriteError> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
            .map_err(Error::from)?;
        crate::power::open_for_writes(&tx)?;
        let brought = bring_back(&tx, did, now_micros)?;
        tx.commit().map_err(Error::from)?;
        if brought.is_some() {
            self.announce();
        }
        Ok(brought)
    }
}

/// The highest revision that a relay takes at this time.
fn borne(now_micros: u64) -> i64 {
    Tid::from_parts(now_micros.saturating_add(BORNE), 0x3ff)
        .and_then(rev_value)
        .unwrap_or(i64::MAX)
}

/// [`Store::bring_back`], but for the end of the transaction.
fn bring_back(
    tx: &Transaction<'_>,
    did: &str,
    now_micros: u64,
) -> Result<Option<(Tid, Tid)>, WriteError> {
    let sql = |e: rusqlite::Error| WriteError::Store(e.into());
    let row: Option<(i64, i64, bool)> = tx
        .query_row(
            "SELECT id, rev, status IS NULL FROM account
             WHERE did = ?1 AND status IS NOT 'deleted'",
            [did],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(sql)?;
    let (id, had, is_active) = row.ok_or(WriteError::NoSuchAccount)?;
    let borne = borne(now_micros);
    if had <= borne {
        return Ok(None);
    }
    let (commit, key, doc) = head_of(tx, id)?;
    let key = key.ok_or(WriteError::NoSigningKey)?;
    if doc.is_some_and(|doc| atproto_key(&doc) != Some(key.public())) {
        return Err(WriteError::KeyNotInDocument);
    }
    // It signs a commit and takes the revision back: what is copied meanwhile would be of
    // one that there is no more, and after a change of keys nobody would believe it.
    crate::still::takes_writes_by(tx, did, Some(&key.public()), Some(now_micros))?;
    // One that is a little ahead, as a relay bears it, may have been taken.
    let taken: Option<i64> = tx
        .query_row(
            "SELECT max(rev) FROM (
                SELECT max(rev) AS rev FROM node WHERE account = ?1 AND rev <= ?2
                UNION ALL SELECT max(rev) FROM record WHERE account = ?1 AND rev <= ?2)",
            (id, borne),
            |row| row.get(0),
        )
        .map_err(sql)?;
    let taken = taken.map(rev_column).transpose()?;
    let rev = Tid::next(taken, now_micros, CLOCK_ID).ok_or(WriteError::Clock)?;
    let number = rev_value(rev).ok_or(WriteError::Clock)?;
    for table in [
        "UPDATE node SET rev = ?2 WHERE account = ?1 AND rev > ?2",
        "UPDATE record SET rev = ?2 WHERE account = ?1 AND rev > ?2",
    ] {
        tx.execute(table, (id, number)).map_err(sql)?;
    }
    let (cid, bytes) = signed(did, rev, commit.data, &key);
    tx.execute(
        "UPDATE account SET commit_cid = ?2, commit_bytes = ?3, rev = ?4 WHERE id = ?1",
        (id, cid.as_bytes().as_slice(), &bytes, number),
    )
    .map_err(sql)?;
    // One that is not active here is told of when it becomes so.
    if is_active {
        crate::write::append_sync(tx, id, did, now_micros)?;
    }
    Ok(Some((rev_column(had)?, rev)))
}
