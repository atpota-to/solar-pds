//! What is owed to others: the heads of repos to the hosts of their spaces, and
//! word that a registration has lapsed or a space was deleted to the services
//! that asked to be told.
//!
//! What is owed is in the tables with what it is owed for, and what came of the
//! last try with it: see `told` for repos, and `listeners`.

use super::host::policy_column;
use super::repo::digest_column;
use super::told::{GIVE_UP_TRIES, GIVEN_UP};
use super::{Outcome, Owed, schema};
use crate::{Error, Store, rev_column};
use solarpds_space::Policy;
use solarpds_syntax::SpaceRef;

/// The repos whose heads are owed, by what their rows say.
///
/// What it says of a row alone is what the index `space_repo_owed` says, word
/// for word, or SQLite would not use that and would read every repo. So the 8
/// and the 0 stand here as they are.
macro_rules! owed_repos {
    ($which:literal) => {
        concat!(
            "SELECT r.id, s.uri, a.did, r.rev, r.data, r.told, r.owed_since, r.tries,
                    s.host, s.policy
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

/// Who it is for to take a repo's head.
enum Judge {
    /// The host of a space elsewhere.
    Elsewhere,
    /// This store.
    Here,
    /// This store, and it cannot for now: an app has to be asked for an
    /// authority that is not active, and so cannot ask.
    Nobody,
}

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
            let judge = self.who_judges(&space, row.get(8)?, row.get(9)?)?;
            let did = row.get(2)?;
            let rev = rev_column(number)?;
            let data = digest_column(row.get_ref(4)?.as_blob().map_err(rusqlite::Error::from)?)?;
            let owed_since = row
                .get::<_, Option<i64>>(6)?
                .filter(|since| *since != GIVEN_UP)
                .and_then(|since| u64::try_from(since).ok());
            let tries = u32::try_from(row.get::<_, i64>(7)?).unwrap_or(u32::MAX);
            let more = match judge {
                Judge::Nobody => continue,
                Judge::Elsewhere => each(Owed::Repo {
                    repo,
                    space,
                    did,
                    rev,
                    data,
                    owed_since,
                    tries,
                }),
                Judge::Here => each(Owed::Judge {
                    repo,
                    space,
                    did,
                    rev,
                    data,
                    owed_since,
                    tries,
                }),
            };
            if !more {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Who is to take the head of a repo in a space, given the space's host
    /// here, if it has one, and its policy.
    fn who_judges(
        &self,
        space: &str,
        host: Option<i64>,
        policy: Option<String>,
    ) -> Result<Judge, Error> {
        let active = match host {
            Some(host) => self
                .conn
                .prepare_cached("SELECT 1 FROM account WHERE id = ?1 AND status IS NULL")?
                .exists([host])?,
            None => {
                let space =
                    SpaceRef::new(space).map_err(|_| Error::Corrupt("a stored space reference"))?;
                let authority = space.authority();
                self.conn
                    .prepare_cached("SELECT 1 FROM account WHERE did = ?1 AND status IS NULL")?
                    .exists([authority.as_str()])?
            }
        };
        Ok(match (host, active) {
            (_, true) => Judge::Here,
            (None, false) => Judge::Elsewhere,
            (Some(_), false) => match policy.as_deref().map(policy_column) {
                Some(Ok(Policy::Managed { .. })) => Judge::Nobody,
                // One that cannot be read is said to be so to whoever judges.
                // To fail here would be to hold up everything else.
                _ => Judge::Here,
            },
        })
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
            Owed::Repo { repo, rev, .. } => self.repo_outcome(*repo, *rev, outcome, now_micros),
            Owed::Judge {
                repo, rev, space, ..
            } => {
                let space = SpaceRef::new(space)
                    .map_err(|_| Error::Corrupt("the reference of a space that is owed word"))?;
                if self.judged_here(&self.conn, space)? {
                    self.repo_outcome(*repo, *rev, outcome, now_micros)
                } else {
                    // The space has moved away since, and its new host has
                    // heard nothing.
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
