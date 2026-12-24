//! Spaces whose authority is an account here: making one, changing its policy
//! and deleting it.
//!
//! The authority's half of a space is its policy, its list of members (see
//! `members`), its set of writers (see `writers`) and the services that asked
//! to be told what happens in it (see `listeners`). It has a revision of its
//! own, which moves on whenever the set of writers does, so that somebody who
//! follows the space knows what they have missed. A space's row is never
//! deleted, so that revision goes on when the space is deleted and made again.
//!
//! Each change here is one transaction, with the records it is published as in
//! the authority's own repo.

use super::repo::next_tid;
use super::{
    Bound, Changed, Hosted, SpaceCommitted, SpaceError, SpaceStep, Standing, listeners, same,
    schema,
};
use crate::session::micros;
use crate::{Account, Error, Store, WriteError, account_row, rev_column};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::from_json;
use solarpds_space::Policy;
use solarpds_syntax::{Did, SpaceRef};

/// The most spaces that are not deleted one account can be the authority of.
pub const MAX_SPACES: i64 = 256;

/// For how long after its deletion at least a space is said to have been
/// deleted, in microseconds: thirty days. After that it is as if it had never
/// been, since that somebody had such a space is nobody's business for ever.
pub const TELL_DELETED_MICROS: u64 = 30 * 24 * 60 * 60 * 1_000_000;

/// The clock identifier in a space's own revisions. A write by somebody here
/// moves two revisions on at the same moment, their repo's and the space's.
/// Were both made from the time alone they would be one and the same, and
/// whoever follows the space, and is told both, could take one for the other
/// and not notice.
pub(super) const SPACE_CLOCK_ID: u16 = 1;

/// A policy as it is kept.
fn policy_text(policy: &Policy) -> Result<String, Error> {
    let mut drisl = Vec::new();
    let mut json = Vec::new();
    if !policy.json().encode(&mut drisl) || solarpds_drisl::to_json(&drisl, &mut json).is_err() {
        return Err(Error::Corrupt("a space's policy cannot be written"));
    }
    String::from_utf8(json).map_err(|_| Error::Corrupt("a space's policy is not UTF-8"))
}

/// A policy from where it is kept.
pub(super) fn policy_column(text: &str) -> Result<Policy, Error> {
    from_json(text.as_bytes())
        .ok()
        .and_then(|value| Policy::read(&value).ok())
        .ok_or(Error::Corrupt("a stored space policy cannot be read"))
}

/// A space's reference, from what the tables have.
pub(super) fn stored_space(uri: &str) -> Result<SpaceRef<'_>, Error> {
    SpaceRef::new(uri).map_err(|_| Error::Corrupt("a stored space reference"))
}

/// The policy a space has at this moment, or none if it has been deleted.
/// [`Hosted`] says what it was when it was read, and whatever goes by the policy
/// looks again in its own transaction. An error if the space has left with its
/// authority since.
pub(super) fn policy_now(conn: &Connection, space: &Hosted) -> Result<Option<Policy>, SpaceError> {
    let found: Option<Option<String>> = conn
        .prepare_cached("SELECT policy FROM space WHERE id = ?1 AND host = ?2")?
        .query_row((space.id, space.account.id), |row| row.get(0))
        .optional()?;
    let policy = found.ok_or(SpaceError::NoSpace)?;
    Ok(policy.as_deref().map(policy_column).transpose()?)
}

/// The same for what a deleted space has nothing of any more: to that it is as
/// if there were none.
pub(super) fn live(conn: &Connection, space: &Hosted) -> Result<Policy, SpaceError> {
    policy_now(conn, space)?.ok_or(SpaceError::NoSpace)
}

/// Makes an account the host of a space of its own, with this policy and
/// nothing else changed. The space may be new, have been deleted, or have been
/// with another server. One that is here and is not deleted gets the policy
/// alone.
pub(super) fn take_on(
    tx: &Transaction<'_>,
    account: &Account,
    space: SpaceRef<'_>,
    policy: &Policy,
) -> Result<i64, SpaceError> {
    let found: Option<(i64, bool)> = tx
        .query_row(
            "SELECT id, host IS NOT NULL AND policy IS NOT NULL FROM space WHERE uri = ?1",
            [space.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if !matches!(found, Some((_, true))) {
        let spaces: i64 = tx.query_row(
            "SELECT count(*) FROM space WHERE host = ?1 AND policy IS NOT NULL",
            [account.id],
            |row| row.get(0),
        )?;
        if spaces >= MAX_SPACES {
            return Err(SpaceError::TooMany(Bound::Spaces));
        }
    }
    let policy = policy_text(policy)?;
    let id = match found {
        Some((id, _)) => {
            tx.execute(
                "UPDATE space SET host = ?2, policy = ?3, deleted = NULL, was_personal = 0
                 WHERE id = ?1",
                (id, account.id, policy),
            )?;
            id
        }
        None => {
            tx.execute(
                "INSERT INTO space (uri, host, policy) VALUES (?1, ?2, ?3)",
                (space.as_str(), account.id, policy),
            )?;
            tx.last_insert_rowid()
        }
    };
    listeners::undelete(tx, id)?;
    // Others here may have written in it while it was elsewhere, and its host
    // there may not have answered. It is judged here from now on, or once the
    // account is active.
    tx.execute(
        "UPDATE space_repo SET owed_since = NULL, tries = 0
         WHERE space = ?1 AND account IN (SELECT id FROM account)
           AND (told IS NULL OR told < rev)",
        [id],
    )?;
    Ok(id)
}

impl Store {
    /// Whether word of a repo in this space is judged in this store and sent to
    /// nobody: whether its authority is an account that is active here. One
    /// that is not lives elsewhere, or may, whatever is here of its spaces: it
    /// is on its way in, or has left them behind.
    pub(super) fn judged_here(
        &self,
        conn: &Connection,
        space: SpaceRef<'_>,
    ) -> Result<bool, Error> {
        Ok(conn
            .prepare_cached("SELECT 1 FROM account WHERE did = ?1 AND status IS NULL")?
            .exists([space.authority().as_str()])?)
    }

    /// Moves a space's own revision on. `past` is a revision the new one has to
    /// come after besides the space's own.
    ///
    /// Whoever listens is to be told of the step, so this is when those whose
    /// registrations have ended are owed word of that instead.
    pub(super) fn next_step(
        &self,
        tx: &Transaction<'_>,
        space: i64,
        past: Option<i64>,
        now_micros: u64,
    ) -> Result<SpaceStep, SpaceError> {
        let prev: Option<i64> = tx
            .prepare_cached("SELECT rev FROM space WHERE id = ?1")?
            .query_row([space], |row| row.get(0))?;
        let (rev, number) = next_tid(prev.max(past), now_micros, SPACE_CLOCK_ID)?;
        tx.prepare_cached("UPDATE space SET rev = ?2 WHERE id = ?1")?
            .execute((space, number))?;
        self.lapse(tx, space, now_micros)?;
        Ok(SpaceStep {
            rev,
            prev: prev.map(rev_column).transpose()?,
        })
    }

    /// Runs a change by a space's authority in one transaction, which is undone
    /// if it fails.
    pub(super) fn change(
        &self,
        account: &Account,
        change: impl FnOnce(&Transaction<'_>) -> Result<Changed, SpaceError>,
    ) -> Result<Changed, SpaceError> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if self.account_status(account)?.is_some() {
            return Err(SpaceError::Write(WriteError::Deactivated));
        }
        let changed = change(&tx)?;
        tx.commit()?;
        self.announce();
        Ok(changed)
    }

    /// Refuses a policy that lets others read what the account writes, if they
    /// could not check what they read: see [`Store::spaces_on`].
    fn others_can_read(&self, account: &Account, policy: &Policy) -> Result<(), SpaceError> {
        if *policy != Policy::Personal && !self.spaces_on(account)? {
            return Err(SpaceError::SpacesOff);
        }
        Ok(())
    }

    /// A space whose authority is an account here, deleted ones included.
    /// `None` for every other: it says nothing of whether there is one.
    pub fn hosted_space(&self, space: SpaceRef<'_>) -> Result<Option<Hosted>, Error> {
        if !schema::present(&self.conn)? {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT a.id, a.did, a.commit_cid, a.rev, a.data_cid, a.handle,
                    s.id, s.uri, s.policy, s.rev, s.deleted, s.was_personal
             FROM space s JOIN account a ON a.id = s.host
             WHERE s.uri = ?1",
        )?;
        let mut found = stmt.query([space.as_str()])?;
        let Some(row) = found.next()? else {
            return Ok(None);
        };
        let standing = match row.get::<_, Option<String>>(8)? {
            Some(policy) => Standing::Live(policy_column(&policy)?),
            None => Standing::Deleted {
                at_micros: row
                    .get::<_, Option<i64>>(10)?
                    .and_then(|at| u64::try_from(at).ok())
                    .unwrap_or(0),
                personal: row.get(11)?,
            },
        };
        Ok(Some(Hosted {
            id: row.get(6)?,
            account: account_row(row)?,
            uri: row.get(7)?,
            standing,
            rev: row.get::<_, Option<i64>>(9)?.map(rev_column).transpose()?,
        }))
    }

    /// Whether somebody who asks after this space is told that it has been
    /// deleted, rather than that there is none. `who` is who they have proved
    /// to be, if they have.
    ///
    /// They are for [`TELL_DELETED_MICROS`], and for as long as a service that
    /// had asked to be told has not been: that one asks again to make sure, and
    /// goes by the answer. Of a space that was for its authority alone nobody
    /// else is told.
    pub fn space_tells_deleted(
        &self,
        space: &Hosted,
        who: Option<Did<'_>>,
        now_micros: u64,
    ) -> Result<bool, Error> {
        let Standing::Deleted {
            at_micros,
            personal,
        } = space.standing
        else {
            return Ok(false);
        };
        if personal && who.is_none_or(|who| who.as_str() != space.account.did) {
            return Ok(false);
        }
        if now_micros < at_micros.saturating_add(TELL_DELETED_MICROS) {
            return Ok(true);
        }
        listeners::deletion_owed(&self.conn, space.id)
    }

    /// Whether the space's authority has an account here and the space is not
    /// with it: the account has moved away, or is still on its way in. Somebody
    /// who brings word for the space has then an old document of its authority,
    /// or a new one too early, and is to ask again later.
    pub fn space_authority_away(&self, space: SpaceRef<'_>) -> Result<bool, Error> {
        let away: bool = self
            .conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM account WHERE did = ?1 AND status IS NOT NULL)",
            )?
            .query_row([space.authority().as_str()], |row| row.get(0))?;
        if !away || !schema::present(&self.conn)? {
            return Ok(away);
        }
        let here: bool = self
            .conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM space WHERE uri = ?1 AND host IS NOT NULL)",
            )?
            .query_row([space.as_str()], |row| row.get(0))?;
        Ok(!here)
    }

    /// Makes the account a space of its own under a policy, or makes one again
    /// that it had deleted or taken along to another server. Its own revision, and
    /// its authority's repo's, go on from where they were, and there is nothing in
    /// that repo: see [`Store::begin_anew`].
    ///
    /// Under a policy that is published, the authority's repo has a record of
    /// it at once, and the authority is the space's first writer.
    pub fn space_create(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        policy: &Policy,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        if space.authority().as_str() != account.did {
            return Err(SpaceError::NotTheAuthority);
        }
        let changed = self.change(account, |tx| {
            schema::ensure(tx)?;
            if self.is_live(space)? {
                return Err(SpaceError::SpaceExists);
            }
            self.others_can_read(account, policy)?;
            let mut emptied = self.begin_anew(tx, account, space, now_micros)?;
            let id = take_on(tx, account, space, policy)?;
            // One of this name may have gone to another server from here, and who had been
            // taken out of that one is known still.
            tx.execute("DELETE FROM space_writer WHERE space = ?1", [id])?;
            let published = self.publish_policy(tx, account, space, policy, now_micros)?;
            if let (Some(done), None) = (&mut emptied, &published) {
                self.note_writer(tx, space, &account.did, done, now_micros)?;
            }
            Ok(Changed {
                repo: latest(emptied, published),
                removed: Vec::new(),
            })
        })?;
        self.clear_spare_rows(now_micros);
        Ok(changed)
    }

    /// Whether a space is here with a policy, its authority being an account here.
    pub(super) fn is_live(&self, space: SpaceRef<'_>) -> Result<bool, Error> {
        Ok(self
            .hosted_space(space)?
            .is_some_and(|hosted| hosted.policy().is_some()))
    }

    /// Lets go of what is left of a space of the account's own that is not here,
    /// before one is made in its place: what the account had written in it, for
    /// whoever is let in to the new one was not to read that, and what was known of
    /// it at another server.
    ///
    /// The repo of a space that was deleted is empty already. One that has gone to
    /// another server with its authority is still here.
    pub(super) fn begin_anew(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
        space: SpaceRef<'_>,
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        same::forget(tx, account.id, space)?;
        self.clear_in(tx, account, space, &|_| true, now_micros)
    }

    /// Changes a space's policy. One of another type than it had has nothing
    /// of the old one's: a list of members goes, and does not come back with
    /// its policy.
    ///
    /// The set of writers stays as it is, and so do registrations: nobody is
    /// judged again for what they wrote before. A writer goes by
    /// [`Store::space_writer_remove`].
    pub fn space_update(
        &self,
        space: &Hosted,
        policy: &Policy,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let account = &space.account;
        let uri = stored_space(&space.uri)?;
        self.change(account, |tx| {
            let before = live(tx, space)?;
            self.others_can_read(account, policy)?;
            tx.execute(
                "UPDATE space SET policy = ?2 WHERE id = ?1",
                (space.id, policy_text(policy)?),
            )?;
            if !before.same_type(policy) {
                tx.execute("DELETE FROM space_member WHERE space = ?1", [space.id])?;
            }
            let repo = if before.publishes_members() == policy.publishes_members() {
                self.publish_policy(tx, account, uri, policy, now_micros)?
            } else {
                self.publish_all(tx, account, uri, now_micros)?
            };
            Ok(Changed {
                repo,
                removed: Vec::new(),
            })
        })
    }

    /// Deletes a space: its policy, its members, its writers and what its
    /// authority's repo has in it. Others' repos stay, and services that asked
    /// to be told are owed word of it, also those whose registrations have
    /// ended. One that is deleted already is left as it is.
    ///
    /// Nobody else is told: what others wrote in the space is theirs, and goes
    /// on being written by their servers.
    pub fn space_delete(&self, space: &Hosted, now_micros: u64) -> Result<(), SpaceError> {
        self.change(&space.account, |tx| self.delete_in(tx, space, now_micros))?;
        self.clear_spare_rows(now_micros);
        Ok(())
    }

    /// The same inside the caller's transaction, whether or not the account is
    /// active.
    pub(super) fn delete_in(
        &self,
        tx: &Transaction<'_>,
        space: &Hosted,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let account = &space.account;
        let uri = stored_space(&space.uri)?;
        let Some(policy) = policy_now(tx, space)? else {
            return Ok(Changed::default());
        };
        tx.execute(
            "UPDATE space SET policy = NULL, deleted = ?2, was_personal = ?3 WHERE id = ?1",
            (space.id, micros(now_micros)?, policy == Policy::Personal),
        )?;
        for table in ["space_member", "space_since"] {
            tx.execute(&format!("DELETE FROM {table} WHERE space = ?1"), [space.id])?;
        }
        let writers = tx.execute("DELETE FROM space_writer WHERE space = ?1", [space.id])?;
        if writers != 0 {
            // The set of writers is another now. Somebody who listens may hear
            // nothing of the deletion, if the space is made again first. By
            // the revision that the next step follows they see that they missed
            // something, and only the list of writers, read from its beginning,
            // says who has gone.
            self.next_step(tx, space.id, None, now_micros)?;
        }
        listeners::owe_deletion(tx, space.id, now_micros)?;
        let mut repo = self.clear_in(tx, account, uri, &|_| true, now_micros)?;
        if let Some(done) = &mut repo {
            self.note_writer(tx, uri, &account.did, done, now_micros)?;
        }
        Ok(Changed {
            repo,
            removed: Vec::new(),
        })
    }
}

/// The commit of the last of these that made one, as if all had been one: if
/// the first of them put the first things in the repo, this did.
pub(super) fn latest(
    before: Option<SpaceCommitted>,
    after: Option<SpaceCommitted>,
) -> Option<SpaceCommitted> {
    match (before, after) {
        (Some(before), Some(after)) => Some(SpaceCommitted {
            first: before.first,
            ..after
        }),
        (before, after) => after.or(before),
    }
}
