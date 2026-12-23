//! What is owed to others, and those who asked to be told.
//!
//! A repo's host tells the space's host of each new head: what is owed is in
//! `space_repo` with the commit (see `told`). A space's host tells the
//! services that registered with it, and, for a space elsewhere, knows which
//! credentials its authority has taken back.
//!
//! Of the bodies only those about repos are here yet: the halves of
//! [`Store::space_owed`] and [`Store::space_outcome`].

use super::repo::digest_column;
use super::told::{GIVE_UP_TRIES, GIVEN_UP};
use super::{Hosted, Listener, Outcome, Owed, SpaceError, schema};
use crate::{Error, Store, rev_column};
use solarpds_syntax::Tid;

impl Store {
    /// Registers a service to be told of what happens in a space, or does so
    /// again. Answers with the space's revision, if it has one: what the
    /// service has not to have missed.
    pub fn space_listen(
        &self,
        space: &Hosted,
        listener: Listener<'_>,
        now_micros: u64,
    ) -> Result<Option<Tid>, SpaceError> {
        let _ = (space, listener, now_micros);
        Ok(None)
    }

    /// The services whose registrations have not ended, each with where it is
    /// told and its secret.
    pub fn space_listeners(
        &self,
        space: &str,
        now_micros: u64,
    ) -> Result<Vec<(String, String)>, Error> {
        let _ = (space, now_micros);
        Ok(Vec::new())
    }

    /// Remembers that a space's authority has taken credentials back, by their
    /// ids, until they would have ended by themselves.
    pub fn space_revoke(
        &self,
        space: &str,
        jtis: &[&str],
        until_micros: u64,
    ) -> Result<(), SpaceError> {
        let _ = (space, jtis, until_micros);
        Ok(())
    }

    /// Whether a credential for a space has been taken back.
    pub fn space_is_revoked(&self, space: &str, jti: &str) -> Result<bool, Error> {
        let _ = (space, jti);
        Ok(false)
    }

    /// Up to `most` of what is owed, by accounts that are active, while the
    /// power state lets it be sent; nothing otherwise. Left out is a host that
    /// has been given up on, until the repo is next written to.
    ///
    /// What a host has just taken is not on disk yet, so a row that says it is
    /// owed is not believed alone.
    pub fn space_owed(&self, most: usize) -> Result<Vec<Owed>, Error> {
        let mut owed = Vec::new();
        if !schema::present(&self.conn)? {
            return Ok(owed);
        }
        match crate::power::open_for_writes(&self.conn) {
            Err(Error::WritesClosed) => return Ok(owed),
            other => other?,
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT r.id, s.uri, a.did, r.rev, r.data, r.told, r.owed_since, r.tries
             FROM space_repo r JOIN space s ON s.id = r.space JOIN account a ON a.id = r.account
             WHERE (r.told IS NULL OR r.told < r.rev) AND a.status IS NULL
               AND (r.tries < ?1 OR r.owed_since IS NOT ?2)
             ORDER BY r.id",
        )?;
        let mut found = stmt.query((GIVE_UP_TRIES, GIVEN_UP))?;
        while let Some(row) = found.next()? {
            if owed.len() >= most {
                break;
            }
            let repo = row.get(0)?;
            let rev: i64 = row.get(3)?;
            if !self.is_owed(repo, rev, row.get(5)?) {
                continue;
            }
            owed.push(Owed::Repo {
                repo,
                space: row.get(1)?,
                did: row.get(2)?,
                rev: rev_column(rev)?,
                data: digest_column(row.get_ref(4)?.as_blob().map_err(rusqlite::Error::from)?)?,
                owed_since: row
                    .get::<_, Option<i64>>(6)?
                    .filter(|since| *since != GIVEN_UP)
                    .and_then(|since| u64::try_from(since).ok()),
                tries: u32::try_from(row.get::<_, i64>(7)?).unwrap_or(u32::MAX),
            });
        }
        Ok(owed)
    }

    /// What came of telling somebody what was owed.
    pub fn space_outcome(
        &self,
        owed: &Owed,
        outcome: Outcome,
        now_micros: u64,
    ) -> Result<(), Error> {
        match owed {
            Owed::Repo { repo, rev, .. } => self.repo_outcome(*repo, *rev, outcome, now_micros),
            Owed::Listener { .. } => Ok(()),
        }
    }
}
