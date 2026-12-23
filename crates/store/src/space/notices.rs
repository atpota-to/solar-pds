//! What is owed to others: the heads of repos to the hosts of their spaces, and
//! word that a registration has lapsed or a space was deleted to the services
//! that asked to be told.
//!
//! What is owed is in the tables with what it is owed for, and what came of the
//! last try with it: see `told` for repos, and `listeners`.

use super::repo::digest_column;
use super::told::{GIVE_UP_TRIES, GIVEN_UP};
use super::{Outcome, Owed, schema};
use crate::{Error, Store, rev_column};
use solarpds_syntax::SpaceRef;

/// The repos whose heads are owed, by what their rows say.
///
/// What it says of a row alone is what the index `space_repo_owed` says, word
/// for word, or SQLite would not use that and would read every repo. So the 8
/// and the 0 stand here as they are.
macro_rules! owed_repos {
    ($which:literal) => {
        concat!(
            "SELECT r.id, s.uri, a.did, r.rev, r.data, r.told, r.owed_since, r.tries
             FROM space_repo r JOIN space s ON s.id = r.space JOIN account a ON a.id = r.account
             WHERE (r.told IS NULL OR r.told < r.rev) AND a.status IS NULL
               AND (r.tries < 8 OR r.owed_since IS NOT 0) AND ",
            $which,
            " ORDER BY r.id"
        )
    };
}

/// All of them.
const OWED_REPOS: &str = owed_repos!("?1 IS NULL");
/// One of them, found by its number and not among all.
const OWED_REPO: &str = owed_repos!("r.id = ?1");
const _: () = assert!(GIVE_UP_TRIES == 8 && GIVEN_UP == 0);

impl Store {
    /// Up to `most` of what is owed: see [`Store::space_each_owed`].
    pub fn space_owed(&self, most: usize) -> Result<Vec<Owed>, Error> {
        let mut owed = Vec::new();
        if most != 0 {
            self.space_each_owed(&mut |one| {
                owed.push(one);
                owed.len() < most
            })?;
        }
        Ok(owed)
    }

    /// Everything that is owed, by accounts that are active, while the power
    /// state lets it be sent, until `each` says no; nothing otherwise. Left out
    /// is a host that has been given up on, until the repo is next written to.
    ///
    /// The order is always the same, so whoever can take only a few passes over
    /// what is not to be tried yet, and goes on: what is stuck does not hold up
    /// the rest.
    ///
    /// What somebody has just taken is not on disk yet, so a row that says it is
    /// owed is not believed alone.
    pub fn space_each_owed(&self, each: &mut dyn FnMut(Owed) -> bool) -> Result<(), Error> {
        if !schema::present(&self.conn)? {
            return Ok(());
        }
        match crate::power::open_for_writes(&self.conn) {
            Err(Error::WritesClosed) => return Ok(()),
            other => other?,
        }
        if self.each_owed_repo(None, each)? {
            self.each_owed_listener(None, each)?;
        }
        Ok(())
    }

    /// What is owed now where `owed` was: the same, or the repo's newer head, or
    /// `None` if that has been settled, may not be sent any more, or cannot be
    /// while the power state lets nothing be. To be asked just before it is
    /// told, as much can have happened since it was found.
    pub fn space_still_owed(&self, owed: &Owed) -> Result<Option<Owed>, Error> {
        if !schema::present(&self.conn)? {
            return Ok(None);
        }
        match crate::power::open_for_writes(&self.conn) {
            Err(Error::WritesClosed) => return Ok(None),
            other => other?,
        }
        let mut still = None;
        let mut each = |one| {
            still = Some(one);
            false
        };
        match owed {
            Owed::Repo { repo, .. } | Owed::Judge { repo, .. } => {
                self.each_owed_repo(Some(*repo), &mut each)?;
            }
            Owed::Listener { row, .. } => {
                self.each_owed_listener(Some(*row), &mut each)?;
            }
        }
        Ok(still)
    }

    /// The repos' half, or one repo of it. Returns whether `each` wants more.
    fn each_owed_repo(
        &self,
        only: Option<i64>,
        each: &mut dyn FnMut(Owed) -> bool,
    ) -> Result<bool, Error> {
        let mut stmt = self.conn.prepare_cached(match only {
            None => OWED_REPOS,
            Some(_) => OWED_REPO,
        })?;
        let mut found = stmt.query([only])?;
        while let Some(row) = found.next()? {
            let repo = row.get(0)?;
            let number: i64 = row.get(3)?;
            if !self.is_owed(repo, number, row.get(5)?) {
                continue;
            }
            let space: String = row.get(1)?;
            // A reference that is none is said to be so to whoever would send it.
            // To fail here would be to hold up everything else.
            let here = match SpaceRef::new(&space) {
                Ok(space) => self.judged_here(&self.conn, space)?,
                Err(_) => false,
            };
            let did = row.get(2)?;
            let rev = rev_column(number)?;
            let data = digest_column(row.get_ref(4)?.as_blob().map_err(rusqlite::Error::from)?)?;
            let owed_since = row
                .get::<_, Option<i64>>(6)?
                .filter(|since| *since != GIVEN_UP)
                .and_then(|since| u64::try_from(since).ok());
            let tries = u32::try_from(row.get::<_, i64>(7)?).unwrap_or(u32::MAX);
            let one = if here {
                Owed::Judge {
                    repo,
                    space,
                    did,
                    rev,
                    data,
                    owed_since,
                    tries,
                }
            } else {
                Owed::Repo {
                    repo,
                    space,
                    did,
                    rev,
                    data,
                    owed_since,
                    tries,
                }
            };
            if !each(one) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// What came of telling somebody what was owed.
    ///
    /// An answer to a repo's host is only remembered, mostly, and a failure is
    /// written at once. While writes are closed nothing is written.
    pub fn space_outcome(
        &self,
        owed: &Owed,
        outcome: Outcome,
        now_micros: u64,
    ) -> Result<(), Error> {
        match owed {
            Owed::Repo {
                repo, rev, space, ..
            }
            | Owed::Judge {
                repo, rev, space, ..
            } => {
                let space = SpaceRef::new(space)
                    .map_err(|_| Error::Corrupt("the reference of a space that is owed word"))?;
                let judged = matches!(owed, Owed::Judge { .. });
                if self.judged_here(&self.conn, space)? == judged {
                    self.repo_outcome(*repo, *rev, outcome, now_micros)
                } else {
                    // The space's authority has left since, or has come, and
                    // whoever is its host now has heard nothing.
                    Ok(())
                }
            }
            Owed::Listener {
                row,
                deleted,
                owed_since,
                ..
            } => self.listener_outcome(*row, *deleted, *owed_since, outcome, now_micros),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "review31_truth_owed.rs"]
mod review31_truth_owed;

#[cfg(test)]
mod tests {
    use super::*;

    /// One that slips a parameter in, or says it in other words, would read
    /// every repo again and nobody would hear of it.
    #[test]
    fn repos_whose_heads_are_owed_are_found_by_their_index() {
        let plan = schema::plan(OWED_REPOS);
        assert!(
            plan[0].contains("SCAN r USING INDEX space_repo_owed"),
            "{plan:?}"
        );
        assert!(!plan.iter().any(|step| step.contains("TEMP B-TREE")));
    }
}
