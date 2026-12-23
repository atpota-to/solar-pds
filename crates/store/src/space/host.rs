//! Spaces whose authority is an account here: their policy, their members and
//! their set of writers.
//!
//! The set of writers is what a space's host is for: whose repos hold
//! something in it, and at which revision each stands. It has a revision of its
//! own, which moves on whenever the set does, so that somebody who follows the
//! space knows what they have missed.

use super::repo::next_rev;
use super::{
    Bound, Changed, Hosted, SpaceCommitted, SpaceError, SpaceStep, Standing, Writer, schema,
};
use crate::session::micros;
use crate::{Account, Error, Store, account_row, rev_column, rev_value};
use rusqlite::{Connection, OptionalExtension, Transaction};
use solarpds_drisl::from_json;
use solarpds_space::{Access, Decision, Member, Policy};
use solarpds_syntax::{Did, SpaceRef, Tid};

/// The most writers one space keeps.
pub const MAX_WRITERS: i64 = 10_000;

/// How many of them may be accounts that are not on the space's list of
/// members, so that anybody at all writing to a space that lets them cannot
/// keep its members out.
pub const MAX_UNLISTED_WRITERS: i64 = 9_000;

/// How long a writer that was taken out is kept for those who catch up, in
/// microseconds: three days. It goes after that when its room is needed.
const KEEP_REMOVED_MICROS: u64 = 72 * 60 * 60 * 1_000_000;

/// What the tables say of a space whose authority is an account here.
struct Row {
    id: i64,
    /// Its policy; `None` if it has been deleted.
    policy: Option<Policy>,
}

/// A policy as it is kept.
#[expect(dead_code, reason = "for making a space, which is not here yet")]
pub(super) fn policy_text(policy: &Policy) -> Result<String, Error> {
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

/// The space, if its authority is an account here that has it or had it.
fn hosted_row(conn: &Connection, space: SpaceRef<'_>) -> Result<Option<Row>, Error> {
    let found: Option<(i64, Option<String>)> = conn
        .prepare_cached("SELECT id, policy FROM space WHERE uri = ?1 AND host IS NOT NULL")?
        .query_row([space.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    found
        .map(|(id, policy)| {
            Ok(Row {
                id,
                policy: policy.as_deref().map(policy_column).transpose()?,
            })
        })
        .transpose()
}

/// What an account may do in a space, if it is on the list of members.
pub(super) fn member(conn: &Connection, space: i64, did: &str) -> Result<Option<Member>, Error> {
    Ok(conn
        .prepare_cached("SELECT read, write FROM space_member WHERE space = ?1 AND did = ?2")?
        .query_row((space, did), |row| {
            Ok(Member {
                read: row.get(0)?,
                write: row.get(1)?,
            })
        })
        .optional()?)
}

/// Puts a writer's new head in a space's set of writers, and moves the space's
/// own revision on. `None`, and no change, if the set has that head or a newer
/// one already, also if the writer has been taken out since: a notice that was
/// long on its way does not bring it back, and a newer one does.
///
/// Whether the writer may is for the caller. `kept` is for one there is always
/// room for: the authority itself.
pub(super) fn put_writer(
    tx: &Transaction<'_>,
    space: i64,
    did: &str,
    kept: bool,
    rev: Tid,
    data: &[u8; 32],
    now_micros: u64,
) -> Result<Option<SpaceStep>, SpaceError> {
    let rev = rev_value(rev).ok_or(Error::Corrupt("a revision out of range"))?;
    let had: Option<i64> = tx
        .prepare_cached("SELECT repo_rev FROM space_writer WHERE space = ?1 AND did = ?2")?
        .query_row((space, did), |row| row.get(0))
        .optional()?;
    match had {
        Some(had) if had >= rev => return Ok(None),
        Some(_) => {}
        None if kept => {}
        None => make_room(tx, space, did, now_micros)?,
    }
    let step = next_step(tx, space, now_micros)?;
    tx.prepare_cached(
        "INSERT INTO space_writer (space, did, repo_rev, data, space_rev, removed)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL)
         ON CONFLICT (space, did) DO UPDATE SET repo_rev = excluded.repo_rev,
           data = excluded.data, space_rev = excluded.space_rev, removed = NULL",
    )?
    .execute((space, did, rev, data.as_slice(), rev_value(step.rev)))?;
    Ok(Some(step))
}

/// Moves a space's own revision on.
pub(super) fn next_step(
    tx: &Transaction<'_>,
    space: i64,
    now_micros: u64,
) -> Result<SpaceStep, SpaceError> {
    let prev: Option<i64> = tx
        .prepare_cached("SELECT rev FROM space WHERE id = ?1")?
        .query_row([space], |row| row.get(0))?;
    let (rev, number) = next_rev(prev, now_micros)?;
    tx.prepare_cached("UPDATE space SET rev = ?2 WHERE id = ?1")?
        .execute((space, number))?;
    Ok(SpaceStep {
        rev,
        prev: prev.map(rev_column).transpose()?,
    })
}

/// Sees that there is room for one more writer, by letting go those taken out
/// long ago if there is not.
fn make_room(
    tx: &Transaction<'_>,
    space: i64,
    did: &str,
    now_micros: u64,
) -> Result<(), SpaceError> {
    if has_room(tx, space, did)? {
        return Ok(());
    }
    tx.prepare_cached("DELETE FROM space_writer WHERE space = ?1 AND removed < ?2")?
        .execute((
            space,
            micros(now_micros.saturating_sub(KEEP_REMOVED_MICROS))?,
        ))?;
    if has_room(tx, space, did)? {
        Ok(())
    } else {
        Err(SpaceError::TooMany(Bound::Writers))
    }
}

/// Whether there is.
fn has_room(tx: &Transaction<'_>, space: i64, did: &str) -> Result<bool, Error> {
    let all: i64 = tx
        .prepare_cached("SELECT count(*) FROM space_writer WHERE space = ?1")?
        .query_row([space], |row| row.get(0))?;
    if all < MAX_UNLISTED_WRITERS {
        return Ok(true);
    }
    if all >= MAX_WRITERS || member(tx, space, did)?.is_some() {
        return Ok(all < MAX_WRITERS);
    }
    let unlisted: i64 = tx
        .prepare_cached(
            "SELECT count(*) FROM space_writer w WHERE w.space = ?1
               AND NOT EXISTS (SELECT 1 FROM space_member m WHERE m.space = w.space AND m.did = w.did)",
        )?
        .query_row([space], |row| row.get(0))?;
    Ok(unlisted < MAX_UNLISTED_WRITERS)
}

impl Store {
    /// Whether word of a repo in this space is judged in this store and sent to
    /// nobody: its authority is an account here that has it or had it, or one
    /// that is active here and never did.
    pub(super) fn judged_here(
        &self,
        tx: &Transaction<'_>,
        space: SpaceRef<'_>,
    ) -> Result<bool, Error> {
        Ok(tx
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM space WHERE uri = ?1 AND host IS NOT NULL)
                     OR EXISTS (SELECT 1 FROM account WHERE did = ?2 AND status IS NULL)",
            )?
            .query_row((space.as_str(), space.authority().as_str()), |row| {
                row.get(0)
            })?)
    }

    /// Tells a space's own half of a commit to a repo in it, in the commit's
    /// own transaction, if that half is here. What it did is put in `done`.
    ///
    /// The authority is a writer whatever its policy. For anybody else the
    /// policy says; where it says to ask a managing app, that cannot be done
    /// here, and word stays owed as it does to a host elsewhere. A writer that
    /// is refused, or there is no room for, is told nothing: the commit stands,
    /// nobody is owed word of it, and it is in no set of writers, as if another
    /// host had refused the notice.
    pub(super) fn note_writer(
        &self,
        tx: &Transaction<'_>,
        space: SpaceRef<'_>,
        did: &str,
        done: &mut SpaceCommitted,
        now_micros: u64,
    ) -> Result<(), SpaceError> {
        if !self.judged_here(tx, space)? {
            return Ok(());
        }
        let authority = space.authority();
        if let Some(Row {
            id,
            policy: Some(policy),
        }) = hosted_row(tx, space)?
        {
            let own = authority.as_str() == did;
            let decision = if own {
                Decision::Yes
            } else {
                let member = member(tx, id, did)?;
                policy.may(authority, Did::new(did).ok(), member, Access::Write)
            };
            match decision {
                Decision::AskManagingApp => return Ok(()),
                Decision::No => {}
                Decision::Yes => {
                    let put = put_writer(tx, id, did, own, done.rev, &done.data, now_micros);
                    done.step = match put {
                        Err(SpaceError::TooMany(_)) => None,
                        other => other?,
                    };
                }
            }
        }
        done.told = true;
        tx.prepare_cached(
            "UPDATE space_repo SET told = rev, owed_since = NULL, tries = 0 WHERE id = ?1",
        )?
        .execute([done.repo])?;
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

    // What follows has no body yet.

    /// Makes the account a space of its own under a policy, or makes one again
    /// that it had deleted. Its own revision, and its authority's repo's, go on
    /// from where they were.
    pub fn space_create(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        policy: &Policy,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (account, space, policy, now_micros);
        Err(SpaceError::NoSpace)
    }

    /// Changes a space's policy, and takes out the writers it no longer lets.
    pub fn space_update(
        &self,
        space: &Hosted,
        policy: &Policy,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (space, policy, now_micros);
        Err(SpaceError::NoSpace)
    }

    /// Deletes a space: its policy, its members, its writers and what its
    /// authority's repo has in it. Others' repos stay, and services that asked
    /// to be told are owed word of it.
    pub fn space_delete(&self, space: &Hosted, now_micros: u64) -> Result<(), SpaceError> {
        let _ = (space, now_micros);
        Err(SpaceError::NoSpace)
    }

    /// Puts accounts on a space's list of members, or changes what they may
    /// do, and takes out the writers it no longer lets.
    pub fn space_members_put(
        &self,
        space: &Hosted,
        members: &[(Did<'_>, Member)],
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (space, members, now_micros);
        Err(SpaceError::NoSpace)
    }

    /// Takes accounts off the list, and out of the set of writers with it.
    pub fn space_members_remove(
        &self,
        space: &Hosted,
        members: &[Did<'_>],
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (space, members, now_micros);
        Err(SpaceError::NoSpace)
    }

    /// What an account may do in a space, if it is on the list.
    pub fn space_member(&self, space: &Hosted, did: Did<'_>) -> Result<Option<Member>, Error> {
        member(&self.conn, space.id, did.as_str())
    }

    /// The list of members by DID, after one of them.
    pub fn space_members(
        &self,
        space: &Hosted,
        after: Option<&str>,
        each: &mut dyn FnMut(&str, Member) -> bool,
    ) -> Result<(), Error> {
        let _ = (space, after, each);
        Ok(())
    }

    /// Takes a writer out of a space's set of writers. `None` if it was not in
    /// it.
    pub fn space_writer_remove(
        &self,
        space: &Hosted,
        did: Did<'_>,
        now_micros: u64,
    ) -> Result<Option<SpaceStep>, SpaceError> {
        let _ = (space, did, now_micros);
        Ok(None)
    }

    /// Takes the word of another host of a repo's new head. `None` if it was
    /// known, or is older than what is. `judged` is the policy a managing app's
    /// answer was about, if one was asked: it must still be the space's.
    pub fn space_wrote(
        &self,
        space: &Hosted,
        judged: Option<&Policy>,
        did: Did<'_>,
        rev: Tid,
        data: &[u8; 32],
        now_micros: u64,
    ) -> Result<Option<SpaceStep>, SpaceError> {
        let _ = (space, judged, did, rev, data, now_micros);
        Ok(None)
    }

    /// A space's writers in the order in which each was last heard of, those
    /// taken out included, after a revision of the space.
    pub fn space_writers(
        &self,
        space: &Hosted,
        after: Option<Tid>,
        each: &mut dyn FnMut(Writer) -> bool,
    ) -> Result<(), Error> {
        let _ = (space, after, each);
        Ok(())
    }
}
