//! What the hosts of spaces have heard of the repos here.
//!
//! `space_repo.told` is the revision a space's host has taken word of; a repo
//! whose `rev` is another is owed. What came of telling a host is written down
//! at once, so that what a row says is so for every process that has the store:
//! `solarpds` moves accounts while a server runs, and goes by it.
//!
//! It is not waited for until it is on the disk, though. That would double what
//! a write costs the disk, and it is not needed: it is there with the next
//! commit that is waited for, and a power cut before that has a host told once
//! more what it knows, which it passes over.

use super::{Outcome, SpaceHead};
use crate::session::micros;
use crate::{Error, Store, rev_column, rev_value};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_syntax::{SpaceRef, Tid};

/// How many tries it takes at least before a host that cannot be told is given
/// up on. One that is has [`GIVEN_UP`] for the time of its first failure, and
/// this many tries or more. A commit takes one off, so the next write to the
/// repo gives its host one more try.
pub(super) const GIVE_UP_TRIES: i64 = 8;

/// How long it takes at least, in microseconds: seven days.
const GIVE_UP_MICROS: u64 = 7 * 24 * 60 * 60 * 1_000_000;

/// See [`GIVE_UP_TRIES`].
pub(super) const GIVEN_UP: i64 = 0;

/// While this is there, what a connection commits is not waited for until it is
/// on the disk. Everybody sees it at once all the same.
///
/// Nothing but what came of telling somebody is written like this. An app is
/// told that what it wrote is safe, and that has to be so.
struct Unhurried<'c>(&'c Connection);

impl<'c> Unhurried<'c> {
    /// To be made before the transaction, and so dropped after it: inside one
    /// SQLite refuses the change.
    fn new(conn: &'c Connection) -> Result<Unhurried<'c>, Error> {
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(Unhurried(conn))
    }
}

impl Drop for Unhurried<'_> {
    fn drop(&mut self) {
        // It touches no file, so there is nothing that could keep it from being
        // done.
        let _ = self.0.pragma_update(None, "synchronous", "FULL");
    }
}

/// How far word of a repo has come to the host of its space: see
/// [`Store::space_word`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// The host has the repo's head, or has refused it: there is nothing more
    /// to tell it.
    Settled,
    /// The host has an earlier head, and nothing has gone wrong with telling it
    /// of this one so far.
    Under {
        /// The last revision the host is known to have.
        last: Tid,
    },
    /// The host has never had word of the repo, and nothing has gone wrong so
    /// far.
    New,
    /// The host could not be told so far.
    Failing {
        /// When it first could not, in microseconds since 1970.
        since: u64,
        /// How often it has been tried.
        tries: u32,
    },
    /// The host could not be told for so long that it is tried again only when
    /// the repo is next written to.
    GivenUp {
        /// How often it was tried.
        tries: u32,
    },
}

impl Store {
    /// How far word of a repo has come to the host of its space, for whoever
    /// runs the server to see.
    pub fn space_word(&self, head: &SpaceHead) -> Result<Word, Error> {
        type Row = (i64, Option<i64>, Option<i64>, i64);
        let row: Option<Row> = self
            .conn
            .prepare_cached("SELECT rev, told, owed_since, tries FROM space_repo WHERE id = ?1")?
            .query_row([head.repo], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?;
        let Some((rev, told, owed_since, tries)) = row else {
            return Ok(Word::Settled);
        };
        if told.is_some_and(|told| told >= rev) {
            return Ok(Word::Settled);
        }
        let tried = u32::try_from(tries).unwrap_or(u32::MAX);
        Ok(match (owed_since, told) {
            (Some(GIVEN_UP), _) if tries >= GIVE_UP_TRIES => Word::GivenUp { tries: tried },
            (Some(since), _) if since != GIVEN_UP => Word::Failing {
                since: u64::try_from(since).unwrap_or(0),
                tries: tried,
            },
            (_, Some(told)) => Word::Under {
                last: rev_column(told)?,
            },
            (_, None) => Word::New,
        })
    }

    /// What came of telling a space's host of a repo's head at `rev`, or, if
    /// `judged`, of judging it here. That says nothing any more if the space's
    /// authority has come here since, or has left: whoever is the host now has
    /// heard nothing.
    ///
    /// Taken and refused come to the same: the host has nothing more to hear
    /// of that revision. A failure is kept with the time of the first; after
    /// enough of them, over long enough, the host is given up on until the repo
    /// is next written to. While writes are closed nothing is written, and the
    /// notice goes again after waking.
    pub(super) fn repo_outcome(
        &self,
        (repo, space, judged): (i64, SpaceRef<'_>, bool),
        rev: Tid,
        outcome: Outcome,
        now_micros: u64,
    ) -> Result<(), Error> {
        let rev = rev_value(rev).ok_or(Error::Corrupt("a revision out of range"))?;
        let now = micros(now_micros)?;
        let _unhurried = Unhurried::new(&self.conn)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        match crate::power::open_for_writes(&tx) {
            Err(Error::WritesClosed) => return Ok(()),
            other => other?,
        }
        let row: Option<(Option<i64>, i64)> = tx
            .prepare_cached(
                "SELECT owed_since, tries FROM space_repo
                 WHERE id = ?1 AND (told IS NULL OR told < ?2)",
            )?
            .query_row((repo, rev), |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((owed_since, tries)) = row else {
            return Ok(());
        };
        if self.judged_here(&tx, space)? != judged {
            return Ok(());
        }
        let tries = tries.saturating_add(1);
        let since = owed_since.unwrap_or(now);
        let long = since <= micros(now_micros.saturating_sub(GIVE_UP_MICROS))?;
        let (told, owed_since, tries) = match outcome {
            Outcome::Told | Outcome::Refused => (Some(rev), None, 0),
            Outcome::GivenUp => (None, Some(GIVEN_UP), tries.max(GIVE_UP_TRIES)),
            Outcome::Again if long && tries >= GIVE_UP_TRIES => (None, Some(GIVEN_UP), tries),
            // It was tried once more for what was written since it was given up.
            // That goes on, or it would read as given up again.
            Outcome::TooSoon if since == GIVEN_UP => {
                (None, Some(since), tries.min(GIVE_UP_TRIES - 1))
            }
            Outcome::Again | Outcome::TooSoon => (None, Some(since), tries),
        };
        tx.prepare_cached(
            "UPDATE space_repo SET told = ifnull(?2, told), owed_since = ?3, tries = ?4
             WHERE id = ?1",
        )?
        .execute((repo, told, owed_since, tries))?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "told_tests.rs"]
mod tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "review33_written_level.rs"]
mod review33_written_level;
