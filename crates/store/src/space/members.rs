//! A space's list of members, and what of its state is published.
//!
//! The list is what counts. A policy can ask that it, or the list, be published
//! to those who read the space: then they are records in the authority's own
//! repo in it, which only this server writes, in the transaction that changes
//! what they are of. So the two are never seen to differ.

use super::host::{latest, live, stored_space};
use super::repo::after_collection;
use super::{Bound, Changed, Hosted, SpaceCommitted, SpaceError, SpaceStep, SpaceWrite};
use crate::{Account, Error, Store};
use rusqlite::{Connection, OptionalExtension, Transaction};
use solarpds_drisl::{Cid, Value};
use solarpds_space::{
    MEMBER_COLLECTION, Member, POLICY_COLLECTION, POLICY_RKEY, Policy, member_rkey, rkey_member,
};
use solarpds_syntax::{Did, RepoPath, SpaceRef};
use std::collections::BTreeMap;

/// The most members a space can have.
pub const MAX_MEMBERS: i64 = 10_000;

/// How many records are published in one commit, and how many members are read
/// at once: a list of ten thousand is never in memory whole.
const PER_COMMIT: usize = 200;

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

/// Puts one account on a space's list, or changes what it may do. Whether the
/// list is then too long is for [`within_bounds`].
pub(super) fn put_member(
    tx: &Transaction<'_>,
    space: i64,
    did: &str,
    member: Member,
) -> Result<(), SpaceError> {
    if member_path(did).is_none() {
        return Err(SpaceError::BadMember(did.to_owned()));
    }
    tx.prepare_cached(
        "INSERT INTO space_member (space, did, read, write) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (space, did) DO UPDATE SET read = excluded.read, write = excluded.write",
    )?
    .execute((space, did, member.read, member.write))?;
    Ok(())
}

/// Refuses a list that has become too long.
fn within_bounds(tx: &Transaction<'_>, space: i64) -> Result<(), SpaceError> {
    let members: i64 = tx.query_row(
        "SELECT count(*) FROM space_member WHERE space = ?1",
        [space],
        |row| row.get(0),
    )?;
    if members > MAX_MEMBERS {
        return Err(SpaceError::TooMany(Bound::Members));
    }
    Ok(())
}

/// The path of the record a member is published as, if there is one that stands
/// for that DID and no other. Every DID that atproto can look up has one. One
/// that is too long for a record key has not, nor has a `did:web` with a port
/// and a path both.
fn member_path(did: &str) -> Option<String> {
    let rkey = member_rkey(Did::new(did).ok()?);
    let path = format!("{MEMBER_COLLECTION}/{rkey}");
    (rkey_member(&rkey) == did && RepoPath::new(&path).is_ok()).then_some(path)
}

/// Records on their way into the authority's own repo in a space, a few
/// hundred to a commit. All the commits are in the caller's transaction, so
/// nobody sees some of them without the others.
struct Publishing<'t> {
    store: &'t Store,
    tx: &'t Transaction<'t>,
    account: &'t Account,
    space: SpaceRef<'t>,
    now_micros: u64,
    /// The paths of the next commit, each with its record, or none if it is to
    /// have none.
    changes: Vec<(String, Option<Vec<u8>>)>,
    /// What the commits so far came to.
    done: Option<SpaceCommitted>,
}

impl Publishing<'_> {
    /// Puts a record, or takes one away if it is there.
    fn add(&mut self, path: String, record: Option<&Value>) -> Result<(), SpaceError> {
        let record = record.map(encoded).transpose()?;
        self.changes.push((path, record));
        if self.changes.len() >= PER_COMMIT {
            self.commit()?;
        }
        Ok(())
    }

    /// Commits what there is.
    fn commit(&mut self) -> Result<(), SpaceError> {
        let changes = std::mem::take(&mut self.changes);
        let mut writes = Vec::with_capacity(changes.len());
        for (path, record) in &changes {
            let path = RepoPath::new(path)
                .map_err(|_| Error::Corrupt("a published record's path is not one"))?;
            writes.push(match record {
                Some(record) => SpaceWrite::Put { path, record },
                None => SpaceWrite::Delete {
                    path,
                    or_nothing: true,
                },
            });
        }
        let done =
            self.store
                .commit_in(self.tx, self.account, self.space, &writes, self.now_micros)?;
        self.done = latest(self.done.take(), done);
        Ok(())
    }

    /// Takes away the records of members, out of the repo's rows, that are not
    /// to be there: those of accounts that are not on the list, or all if the
    /// list is not published.
    fn take_away(&mut self, space: i64, rows: i64, listed: bool) -> Result<(), SpaceError> {
        let mut from = format!("{MEMBER_COLLECTION}/");
        let end = after_collection(MEMBER_COLLECTION);
        loop {
            let paths: Vec<String> = self
                .tx
                .prepare_cached(
                    "SELECT path FROM space_record
                     WHERE repo = ?1 AND path > ?2 AND path < ?3 ORDER BY path LIMIT ?4",
                )?
                .query_map((rows, &from, &end, PER_COMMIT as i64), |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            let Some(last) = paths.last() else {
                return Ok(());
            };
            from.clone_from(last);
            for path in paths {
                let rkey = path.split_once('/').map_or("", |(_, rkey)| rkey);
                if !listed || member(self.tx, space, &rkey_member(rkey))?.is_none() {
                    self.add(path, None)?;
                }
            }
        }
    }

    /// Publishes each member that is not published yet, or is as something
    /// else, going by the repo's rows if it has any.
    fn add_members(&mut self, space: i64, rows: Option<i64>) -> Result<(), SpaceError> {
        let mut after = String::new();
        loop {
            let page = members_after(self.tx, space, &after)?;
            let Some((last, _)) = page.last() else {
                return Ok(());
            };
            after.clone_from(last);
            for (did, member) in &page {
                let path = member_path(did).ok_or(Error::Corrupt("a member has no key"))?;
                self.add_if_other(path, &member.record(), rows)?;
            }
        }
    }

    /// Puts a record, unless the repo's rows have it already.
    fn add_if_other(
        &mut self,
        path: String,
        record: &Value,
        rows: Option<i64>,
    ) -> Result<(), SpaceError> {
        let there: Option<Vec<u8>> = match rows {
            Some(rows) => self
                .tx
                .prepare_cached("SELECT cid FROM space_record WHERE repo = ?1 AND path = ?2")?
                .query_row((rows, &path), |row| row.get(0))
                .optional()?,
            None => None,
        };
        let cid = Cid::of_drisl(&encoded(record)?);
        if there.as_deref() != Some(cid.as_bytes().as_slice()) {
            self.add(path, Some(record))?;
        }
        Ok(())
    }

    /// Commits the rest, and tells the space of what it all came to: one step
    /// of its revision, however many commits there were.
    fn end(mut self) -> Result<Option<SpaceCommitted>, SpaceError> {
        self.commit()?;
        if let Some(done) = &mut self.done {
            self.store.note_writer(
                self.tx,
                self.space,
                &self.account.did,
                done,
                self.now_micros,
            )?;
        }
        Ok(self.done)
    }
}

/// A record as it is kept.
fn encoded(record: &Value) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    if !record.encode(&mut bytes) {
        return Err(Error::Corrupt("a record to publish cannot be written"));
    }
    Ok(bytes)
}

impl Store {
    /// Something that puts records in the authority's repo.
    fn publishing<'t>(
        &'t self,
        tx: &'t Transaction<'t>,
        account: &'t Account,
        space: SpaceRef<'t>,
        now_micros: u64,
    ) -> Publishing<'t> {
        Publishing {
            store: self,
            tx,
            account,
            space,
            now_micros,
            changes: Vec::new(),
            done: None,
        }
    }

    /// Publishes a policy, or takes away what was published of the last one,
    /// inside the caller's transaction. One that is published is a commit even
    /// if nothing in it is new.
    pub(super) fn publish_policy(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
        space: SpaceRef<'_>,
        policy: &Policy,
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        let mut publishing = self.publishing(tx, account, space, now_micros);
        let path = format!("{POLICY_COLLECTION}/{POLICY_RKEY}");
        publishing.add(path, policy.record().as_ref())?;
        publishing.end()
    }

    /// Makes the records in the authority's repo what the policy and the
    /// members of its space say they are to be, inside the caller's
    /// transaction, whatever was there. `None` if they are that already, which
    /// takes no commit, or the account is not the host of such a space.
    pub(super) fn publish_all(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
        space: SpaceRef<'_>,
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        let Some(hosted) = self.hosted_space(space)? else {
            return Ok(None);
        };
        let Some(policy) = hosted.policy() else {
            return Ok(None);
        };
        let rows: Option<i64> = tx
            .query_row(
                "SELECT rows FROM space_repo WHERE account = ?1 AND space = ?2",
                (account.id, hosted.id),
                |row| row.get(0),
            )
            .optional()?;
        let mut publishing = self.publishing(tx, account, space, now_micros);
        let path = format!("{POLICY_COLLECTION}/{POLICY_RKEY}");
        match policy.record() {
            Some(record) => publishing.add_if_other(path, &record, rows)?,
            None => publishing.add(path, None)?,
        }
        if let Some(rows) = rows {
            publishing.take_away(hosted.id, rows, policy.publishes_members())?;
        }
        if policy.publishes_members() {
            publishing.add_members(hosted.id, rows)?;
        }
        publishing.end()
    }

    /// Puts accounts on a space's list of members, or changes what they may
    /// do. One that is named twice gets what comes last. One that may not write
    /// any more is taken out of the set of writers.
    ///
    /// They are taken in the order in which each is first named, and so are the
    /// steps of the space's revision and the operations of the commit: whoever
    /// reads those sees what was done as it was asked for.
    ///
    /// The authority may do both whatever the list says of it, and stays a
    /// writer.
    ///
    /// All or nothing: one DID that cannot be a member's refuses the whole.
    pub fn space_members_put(
        &self,
        space: &Hosted,
        members: &[(Did<'_>, Member)],
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let members = in_order(members);
        self.change_members(space, now_micros, |tx, listed, removed| {
            let mut records = Vec::new();
            for (did, member) in &members {
                put_member(tx, space.id, did, *member)?;
                if !member.write {
                    self.member_out(tx, space, did, now_micros, removed)?;
                }
                if listed {
                    records.push((*did, Some(member.record())));
                }
            }
            within_bounds(tx, space.id)?;
            Ok(records)
        })
    }

    /// Takes accounts off the list, and out of the set of writers with it. One
    /// that is not on the list is passed over, and stays a writer if it is one:
    /// [`Store::space_writer_remove`] is for that.
    pub fn space_members_remove(
        &self,
        space: &Hosted,
        members: &[Did<'_>],
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        self.change_members(space, now_micros, |tx, listed, removed| {
            let mut records = Vec::new();
            for did in members {
                let did = did.as_str();
                let was = tx
                    .prepare_cached("DELETE FROM space_member WHERE space = ?1 AND did = ?2")?
                    .execute((space.id, did))?;
                if was == 0 {
                    continue;
                }
                self.member_out(tx, space, did, now_micros, removed)?;
                if listed {
                    records.push((did, None));
                }
            }
            Ok(records)
        })
    }

    /// Takes a member that may no longer write out of the set of writers, and
    /// notes the step if it was in it.
    fn member_out(
        &self,
        tx: &Transaction<'_>,
        space: &Hosted,
        did: &str,
        now_micros: u64,
        removed: &mut Vec<(String, SpaceStep)>,
    ) -> Result<(), SpaceError> {
        if did != space.account.did
            && let Some(step) = self.take_out(tx, space.id, did, now_micros)?
        {
            removed.push((did.to_owned(), step));
        }
        Ok(())
    }

    /// Changes a list of members in one transaction. `change` is told whether
    /// the list is published, and answers with the record each member it
    /// changed is then to have.
    fn change_members<'m>(
        &self,
        space: &Hosted,
        now_micros: u64,
        change: impl FnOnce(
            &Transaction<'_>,
            bool,
            &mut Vec<(String, SpaceStep)>,
        ) -> Result<Vec<(&'m str, Option<Value>)>, SpaceError>,
    ) -> Result<Changed, SpaceError> {
        let uri = stored_space(&space.uri)?;
        self.change(&space.account, |tx| {
            let policy = live(tx, space)?;
            if !matches!(policy, Policy::Member { .. }) {
                return Err(SpaceError::PolicyMismatch);
            }
            let mut removed = Vec::new();
            let records = change(tx, policy.publishes_members(), &mut removed)?;
            let mut publishing = self.publishing(tx, &space.account, uri, now_micros);
            for (did, record) in records {
                let path = member_path(did).ok_or(Error::Corrupt("a member has no key"))?;
                publishing.add(path, record.as_ref())?;
            }
            Ok(Changed {
                repo: publishing.end()?,
                removed,
            })
        })
    }

    /// What an account may do in a space, if it is on the list.
    pub fn space_member(&self, space: &Hosted, did: Did<'_>) -> Result<Option<Member>, Error> {
        member(&self.conn, space.id, did.as_str())
    }

    /// The list of members by DID, after one of them, until `each` says no.
    pub fn space_members(
        &self,
        space: &Hosted,
        after: Option<&str>,
        each: &mut dyn FnMut(&str, Member) -> bool,
    ) -> Result<(), Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT did, read, write FROM space_member WHERE space = ?1 AND did > ?2 ORDER BY did",
        )?;
        let mut found = stmt.query((space.id, after.unwrap_or_default()))?;
        while let Some(row) = found.next()? {
            let did = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
            let member = Member {
                read: row.get(1)?,
                write: row.get(2)?,
            };
            if !each(did, member) {
                break;
            }
        }
        Ok(())
    }
}

/// Each account once, where it is first named, with what is said of it last.
fn in_order<'m>(members: &[(Did<'m>, Member)]) -> Vec<(&'m str, Member)> {
    let mut last: BTreeMap<&str, Member> = members
        .iter()
        .map(|(did, member)| (did.as_str(), *member))
        .collect();
    members
        .iter()
        .filter_map(|(did, _)| last.remove_entry(did.as_str()))
        .collect()
}

/// The next [`PER_COMMIT`] members after one of them, by DID.
fn members_after(
    tx: &Transaction<'_>,
    space: i64,
    after: &str,
) -> Result<Vec<(String, Member)>, Error> {
    Ok(tx
        .prepare_cached(
            "SELECT did, read, write FROM space_member
             WHERE space = ?1 AND did > ?2 ORDER BY did LIMIT ?3",
        )?
        .query_map((space, after, PER_COMMIT as i64), |row| {
            Ok((
                row.get(0)?,
                Member {
                    read: row.get(1)?,
                    write: row.get(2)?,
                },
            ))
        })?
        .collect::<Result<_, _>>()?)
}
