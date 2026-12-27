//! New revisions for all there is of spaces, for a store that was put back
//! from a copy.
//!
//! What was written after the copy was made is lost, and others may have read
//! it. A revision never goes back, so those who saw a later one than the copy
//! has take nothing from this server until its revisions have passed what they
//! saw, which nobody here knows. The clock has passed it.
//!
//! The repos of accounts that are not active here keep theirs. Nobody is served
//! them, and one that is of an account which has moved away shows by its revision
//! that it is older than what the account took along: with a new one it would pass
//! for the newer when the account comes back.

use super::repo::{digest_column, next_rev};
use super::{SpaceCommitted, SpaceError, schema};
use crate::{Error, Store};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use solarpds_syntax::SpaceRef;

/// How many repos, or spaces, get theirs in one transaction. A repo's log can
/// be some thousands of rows.
const AT_ONCE: usize = 16;

/// What got a new revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Renewed {
    /// Repos in spaces.
    pub repos: u64,
    /// Repos that keep the one they have, as their accounts are not active here.
    pub kept: u64,
    /// Spaces whose authority is here.
    pub spaces: u64,
}

/// A repo, as far as it is needed here.
struct Row {
    id: i64,
    rows: i64,
    rev: i64,
    told: Option<i64>,
    data: [u8; 32],
    did: String,
    space: i64,
    uri: String,
}

impl Store {
    /// Gives every repo in a space of an account that is active here, and every
    /// space whose authority is here, the next revision by the clock, which has to
    /// be right. What is in them stays as it is.
    ///
    /// The logs of operations are emptied, since what they would tell somebody
    /// who saw more than the copy has is wrong: everybody reads each repo as a
    /// whole once more. And the host of each space is owed word of it.
    ///
    /// It goes a few repos at a time. If it is cut short, it is run again, from
    /// the start.
    pub fn space_renew(&self, now_micros: u64) -> Result<Renewed, SpaceError> {
        self.check_private()?;
        crate::power::open_for_writes(&self.conn)?;
        let mut renewed = Renewed::default();
        if !schema::present(&self.conn)? {
            return Ok(renewed);
        }
        // The spaces first: the repos of writers here move them on again.
        let mut last = 0;
        while self.in_one(|tx| {
            for _ in 0..AT_ONCE {
                let next: Option<i64> = tx
                    .prepare_cached("SELECT min(id) FROM space WHERE id > ?1 AND host IS NOT NULL")?
                    .query_row([last], |row| row.get(0))?;
                let Some(space) = next else {
                    return Ok(false);
                };
                self.next_step(tx, space, None, now_micros)?;
                renewed.spaces += 1;
                last = space;
            }
            Ok(true)
        })? {}
        let mut last = 0;
        while self.in_one(|tx| {
            for _ in 0..AT_ONCE {
                let Some(repo) = repo_after(tx, last)? else {
                    return Ok(false);
                };
                self.renew_repo(tx, &repo, now_micros)?;
                renewed.repos += 1;
                last = repo.id;
            }
            Ok(true)
        })? {}
        renewed.kept = self.conn.query_row(
            "SELECT count(*) FROM space_repo r JOIN account a ON a.id = r.account
             WHERE a.status IS NOT NULL",
            [],
            |row| Ok(row.get::<_, i64>(0)?.unsigned_abs()),
        )?;
        self.announce();
        Ok(renewed)
    }

    /// Runs one transaction of many.
    fn in_one(
        &self,
        work: impl FnOnce(&Transaction<'_>) -> Result<bool, SpaceError>,
    ) -> Result<bool, SpaceError> {
        let began = std::time::Instant::now();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        let more = work(&tx)?;
        tx.commit()?;
        super::rows::let_others_in(began.elapsed());
        Ok(more)
    }

    /// Gives one repo its new revision.
    fn renew_repo(
        &self,
        tx: &Transaction<'_>,
        repo: &Row,
        now_micros: u64,
    ) -> Result<(), SpaceError> {
        let (rev, number) = next_rev(Some(repo.rev), now_micros)?;
        tx.prepare_cached("DELETE FROM space_op WHERE repo = ?1")?
            .execute([repo.rows])?;
        tx.prepare_cached(
            "UPDATE space_repo SET rev = ?2, ops = 0, floor = ?2, told = NULL, owed_since = NULL,
                tries = 0
             WHERE id = ?1",
        )?
        .execute((repo.id, number))?;
        let space =
            SpaceRef::new(&repo.uri).map_err(|_| Error::Corrupt("a stored space's reference"))?;
        let known: Option<(i64, bool)> = tx
            .prepare_cached(
                "SELECT repo_rev, removed IS NULL FROM space_writer WHERE space = ?1 AND did = ?2",
            )?
            .query_row((repo.space, &repo.did), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let is_in = known.is_some_and(|(_, is_in)| is_in);
        // A writer that was taken out and has not written since stays out until it
        // does: at the space's next host too, which goes by the revision that is
        // known of them here.
        let quiet = known.is_some_and(|(at, is_in)| !is_in && at >= repo.rev);
        if quiet {
            tx.prepare_cached(
                "UPDATE space_writer SET repo_rev = ?3, data = ?4 WHERE space = ?1 AND did = ?2",
            )?
            .execute((repo.space, &repo.did, number, repo.data.as_slice()))?;
        }
        // One that is not in the set, though nobody is owed word of it, was refused, or was
        // taken out where the space was before: the space's host is this server then, and
        // knows it.
        let refused = !is_in
            && repo.told.is_some_and(|told| told >= repo.rev)
            && self.judged_here(tx, space)?;
        if quiet || refused {
            tx.prepare_cached("UPDATE space_repo SET told = rev WHERE id = ?1")?
                .execute([repo.id])?;
        } else {
            let mut done = SpaceCommitted {
                repo: repo.id,
                rev,
                data: repo.data,
                cids: Vec::new(),
                step: None,
                told: false,
                first: false,
            };
            self.note_writer(tx, space, &repo.did, &mut done, now_micros)?;
        }
        Ok(())
    }
}

/// The repo after this one, by its number, of an account that is active here.
fn repo_after(tx: &Transaction<'_>, last: i64) -> Result<Option<Row>, Error> {
    let mut stmt = tx.prepare_cached(
        "SELECT r.id, r.rows, r.rev, r.data, a.did, s.id, s.uri, r.told
         FROM space_repo r JOIN account a ON a.id = r.account JOIN space s ON s.id = r.space
         WHERE r.id > ?1 AND a.status IS NULL ORDER BY r.id LIMIT 1",
    )?;
    let mut found = stmt.query([last])?;
    let Some(row) = found.next()? else {
        return Ok(None);
    };
    Ok(Some(Row {
        id: row.get(0)?,
        rows: row.get(1)?,
        rev: row.get(2)?,
        data: digest_column(row.get_ref(3)?.as_blob().map_err(rusqlite::Error::from)?)?,
        did: row.get(4)?,
        space: row.get(5)?,
        uri: row.get(6)?,
        told: row.get(7)?,
    }))
}
