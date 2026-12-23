//! What the hosts of spaces have heard of the repos here.
//!
//! `space_repo.told` is the revision a space's host has taken word of; a repo
//! whose `rev` is another is owed. A host that takes a notice is written down
//! with the next write to that repo and not at once: a sync for each notice
//! would double what a write costs the disk, and a failing disk would send
//! the same notice for ever. Until then it is remembered here, so after a
//! restart a host may be told once more what it knows, which it passes over.
//! Once more and not at every start: a server that has said all there was to say
//! when it started or woke has all that is remembered written down together
//! ([`Store::space_write_told`]), or a repo that nobody writes in any more
//! would be told of each morning.
//!
//! It is written at once when a repo's host has never answered before, since
//! those are counted and bounded, and when it had failed to before.

use super::{Outcome, SpaceHead};
use crate::session::micros;
use crate::{Error, Store, rev_column, rev_value};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use solarpds_syntax::Tid;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// How many repos are remembered before all of them are written down. A disk
/// that takes no writes is the only thing that lets there be more, and then no
/// more than there are repos.
///
/// By its row a repo that is only remembered is owed still, so each look at what
/// is owed reads all of these.
const MAX_REMEMBERED: usize = 64;

/// How many tries it takes at least before a host that cannot be told is given
/// up on. One that is has [`GIVEN_UP`] for the time of its first failure, and
/// this many tries or more. A commit takes one off, so the next write to the
/// repo gives its host one more try.
pub(super) const GIVE_UP_TRIES: i64 = 8;

/// How long it takes at least, in microseconds: seven days.
const GIVE_UP_MICROS: u64 = 7 * 24 * 60 * 60 * 1_000_000;

/// See [`GIVE_UP_TRIES`].
pub(super) const GIVEN_UP: i64 = 0;

/// The hosts' answers that are not on disk yet, by the repo's number.
#[derive(Debug, Default)]
pub(crate) struct Told(RefCell<BTreeMap<i64, Heard>>);

/// One such answer.
#[derive(Debug, Clone, Copy)]
struct Heard {
    /// The revision that was taken.
    rev: i64,
    /// What the row said when it was. If it says something else now, somebody
    /// has written it since, and this no longer counts: as when a space moves
    /// away and its new host has heard nothing.
    over: Option<i64>,
}

impl Told {
    /// The revision a repo's host has taken word of, given what its row says.
    pub(super) fn of(&self, repo: i64, on_disk: Option<i64>) -> Option<i64> {
        match self.0.borrow().get(&repo) {
            Some(heard) if heard.over == on_disk => Some(heard.rev),
            _ => on_disk,
        }
    }

    /// Forgets a repo, whose row says it all now.
    pub(super) fn forget(&self, repo: i64) {
        self.0.borrow_mut().remove(&repo);
    }

    /// Forgets every repo.
    pub(super) fn forget_all(&self) {
        self.0.borrow_mut().clear();
    }

    /// Remembers one. Returns whether there is no room for more.
    fn remember(&self, repo: i64, heard: Heard) -> bool {
        let mut all = self.0.borrow_mut();
        all.insert(repo, heard);
        all.len() >= MAX_REMEMBERED
    }
}

/// How far word of a repo has come to the host of its space, as it is written
/// down: see [`Store::space_word`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// The host has the repo's head, or has refused it: there is nothing more
    /// to tell it.
    Settled,
    /// It is not written down that the host has. A running server that has told
    /// it writes that down with the next write to the repo, or once it has said
    /// all there is to say after it next starts or wakes.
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
    /// runs the server to see. What a running server only remembers is not in
    /// it.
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

    /// Whether a repo's head, at `rev`, is owed to its space's host. `told` is
    /// what its row says.
    pub(super) fn is_owed(&self, repo: i64, rev: i64, told: Option<i64>) -> bool {
        self.told.of(repo, told).is_none_or(|told| told < rev)
    }

    /// What came of telling a space's host of a repo's head at `rev`.
    ///
    /// Taken and refused come to the same: the host has nothing more to hear
    /// of that revision. A failure is written at once, with the time of the
    /// first; after enough of them, over long enough, the host is given up on
    /// until the repo is next written to. While writes are closed nothing is written: an answer is still
    /// remembered, and a failure is not, so that notice goes again after
    /// waking.
    pub(super) fn repo_outcome(
        &self,
        repo: i64,
        rev: Tid,
        outcome: Outcome,
        now_micros: u64,
    ) -> Result<(), Error> {
        let rev = rev_value(rev).ok_or(Error::Corrupt("a revision out of range"))?;
        type Row = (Option<i64>, Option<i64>, i64);
        let row: Option<Row> = self
            .conn
            .prepare_cached("SELECT told, owed_since, tries FROM space_repo WHERE id = ?1")?
            .query_row([repo], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()?;
        let Some((told, owed_since, tries)) = row else {
            return Ok(());
        };
        if self.told.of(repo, told).is_some_and(|told| told >= rev) {
            return Ok(());
        }
        let done = match outcome {
            Outcome::Told | Outcome::Refused => {
                let full = self.told.remember(repo, Heard { rev, over: told });
                if told.is_some() && owed_since.is_none() && tries == 0 && !full {
                    return Ok(());
                }
                self.write_told()
            }
            Outcome::Again | Outcome::GivenUp => {
                let since = owed_since.unwrap_or(micros(now_micros)?);
                let tries = tries.saturating_add(1);
                let long = since <= micros(now_micros.saturating_sub(GIVE_UP_MICROS))?;
                let (since, tries) = if outcome == Outcome::GivenUp {
                    (GIVEN_UP, tries.max(GIVE_UP_TRIES))
                } else if long && tries >= GIVE_UP_TRIES {
                    (GIVEN_UP, tries)
                } else {
                    (since, tries)
                };
                self.write_failed(repo, since, tries)
            }
        };
        match done {
            Err(Error::WritesClosed) => Ok(()),
            other => other,
        }
    }

    /// Writes down all that is remembered of what the hosts of spaces have taken
    /// word of, in one transaction, or in none if nothing is. For a server to
    /// call once it has said all there was to say after a start or a sleep.
    /// While writes are closed it stays remembered.
    pub fn space_write_told(&self) -> Result<(), Error> {
        if self.told.0.borrow().is_empty() {
            return Ok(());
        }
        match self.write_told() {
            Err(Error::WritesClosed) => Ok(()),
            other => other,
        }
    }

    /// Writes down everything remembered. What cannot be stays remembered.
    fn write_told(&self) -> Result<(), Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        {
            let mut write = tx.prepare_cached(
                "UPDATE space_repo SET told = ?2, owed_since = NULL, tries = 0
                 WHERE id = ?1 AND told IS ?3",
            )?;
            for (repo, heard) in &*self.told.0.borrow() {
                write.execute((repo, heard.rev, heard.over))?;
            }
        }
        tx.commit()?;
        self.told.0.borrow_mut().clear();
        Ok(())
    }

    /// Writes down that a repo's host could not be told.
    fn write_failed(&self, repo: i64, since: i64, tries: i64) -> Result<(), Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        tx.prepare_cached("UPDATE space_repo SET owed_since = ?2, tries = ?3 WHERE id = ?1")?
            .execute((repo, since, tries))?;
        tx.commit()?;
        Ok(())
    }
}
