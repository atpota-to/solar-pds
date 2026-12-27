//! A space's set of writers: whose repos hold something in it, and at which
//! revision each stands. It is what a space's host is for.
//!
//! Word of a writer comes with the commit when its repo is here too, and as a
//! notice from its own server when it is not. Either way the policy is looked
//! at in the transaction that takes the writer in. Only what an app has to be
//! asked is asked before, and then the policy has to be the one it was asked
//! under.

use super::host::{live, policy_column};
use super::members::member;
use super::repo::digest_column;
use super::{Bound, Hosted, SpaceCommitted, SpaceError, SpaceStep, Writer, schema};
use crate::session::micros;
use crate::{Error, Store, rev_column, rev_value};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_space::meta::{AllTakenOut, TakenOut};
use solarpds_space::{Access, Decision, Policy};
use solarpds_syntax::{Did, SpaceRef, Tid};

/// The most writers one space keeps, those taken out not long ago included.
pub const MAX_WRITERS: i64 = 10_000;

/// How many of them may be accounts that are not on the space's list of
/// members, so that anybody at all writing to a space that lets them cannot
/// keep its members out.
pub const MAX_UNLISTED_WRITERS: i64 = 9_000;

/// How long a writer that was taken out is kept for those who catch up, in
/// microseconds: three days. It goes after that when its room is needed.
const KEEP_REMOVED_MICROS: u64 = 72 * 60 * 60 * 1_000_000;

/// What stands for the digest of a repo whose writer was taken out at another server,
/// as far as this one was told. It is that of nothing.
pub(super) const NOT_KNOWN: [u8; 32] = [0; 32];

/// How far ahead of the clock another server's revision may be, in
/// microseconds: five minutes. One from the far future would stand for ever,
/// since nothing its repo does later comes after it.
pub(super) const AHEAD_MICROS: u64 = 5 * 60 * 1_000_000;

/// How long ago a writer elsewhere may have written last to be asked for news
/// after a sleep, in microseconds: thirty days.
const ASK_AFTER_MICROS: u64 = 30 * 24 * 60 * 60 * 1_000_000;

/// How many who are on a list are looked at, from one place on, to find some
/// who may write and never have: see
/// [`Store::space_members_unheard`](crate::Store::space_members_unheard).
/// There may be a great many, nearly none of whom is one.
const LOOKED_AT: usize = 1_000;

/// A writer of a space here whose repo is on another server, or somebody who may
/// be one: see
/// [`Store::space_writers_elsewhere`](crate::Store::space_writers_elsewhere) and
/// [`Store::space_members_unheard`](crate::Store::space_members_unheard).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FarWriter {
    /// The number the store has for the space.
    pub(crate) at: i64,
    /// The space.
    pub space: String,
    /// Whose repo it is.
    pub did: String,
    /// The repo's revision, as far as is known here: a later one is news. `None`
    /// if nothing is.
    pub repo_rev: Option<Tid>,
}

/// Puts a writer's row in the set, as one that is in it.
pub(super) fn keep_writer(
    tx: &Transaction<'_>,
    space: i64,
    did: &str,
    (repo_rev, data): (i64, &[u8; 32]),
    space_rev: i64,
) -> Result<(), Error> {
    tx.prepare_cached(
        "INSERT INTO space_writer (space, did, repo_rev, data, space_rev, removed)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL)
         ON CONFLICT (space, did) DO UPDATE SET repo_rev = excluded.repo_rev,
           data = excluded.data, space_rev = excluded.space_rev, removed = NULL",
    )?
    .execute((space, did, repo_rev, data.as_slice(), space_rev))?;
    Ok(())
}

/// Puts down that somebody was taken out where the space was before, or that it was
/// later than is known here. It says nothing of whoever is in the set.
///
/// What they had written is as far as `repo_rev`. Of its digest nothing is said, and
/// nothing goes by it: see [`NOT_KNOWN`].
pub(super) fn keep_taken_out(
    tx: &Transaction<'_>,
    space: i64,
    did: &str,
    repo_rev: i64,
    (space_rev, when): (i64, u64),
) -> Result<(), Error> {
    tx.prepare_cached(
        "INSERT INTO space_writer (space, did, repo_rev, data, space_rev, removed)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (space, did) DO UPDATE SET
           data = iif(repo_rev < excluded.repo_rev, excluded.data, data),
           repo_rev = max(repo_rev, excluded.repo_rev),
           space_rev = max(space_rev, excluded.space_rev), removed = max(removed, excluded.removed)
         WHERE removed IS NOT NULL",
    )?
    .execute((
        space,
        did,
        repo_rev,
        NOT_KNOWN.as_slice(),
        space_rev,
        micros(when)?,
    ))?;
    Ok(())
}

/// Whether somebody is known to have been taken out of a space's set of writers after
/// they came to stand in it like this, and had written no more by then.
pub(super) fn was_taken_out_since(
    tx: &Transaction<'_>,
    space: i64,
    did: &str,
    (repo_rev, space_rev): (i64, i64),
) -> Result<bool, Error> {
    Ok(tx
        .prepare_cached(
            "SELECT 1 FROM space_writer WHERE space = ?1 AND did = ?2 AND removed IS NOT NULL
               AND repo_rev >= ?3 AND space_rev > ?4",
        )?
        .exists((space, did, repo_rev, space_rev))?)
}

/// Has it that somebody was taken out with this revision of the space, and not before.
pub(super) fn taken_out_with(
    tx: &Transaction<'_>,
    space: i64,
    did: &str,
    space_rev: i64,
) -> Result<(), Error> {
    tx.prepare_cached(
        "UPDATE space_writer SET space_rev = ?3
         WHERE space = ?1 AND did = ?2 AND removed IS NOT NULL",
    )?
    .execute((space, did, space_rev))?;
    Ok(())
}

/// Lets go those who were taken out first, if a space has more writers and people
/// taken out than it keeps, as it can once an archive of it has come.
pub(super) fn forget_first_taken_out(tx: &Transaction<'_>, space: i64) -> Result<(), Error> {
    tx.prepare_cached(
        "DELETE FROM space_writer WHERE space = ?1 AND did IN (
           SELECT did FROM space_writer WHERE space = ?1 AND removed IS NOT NULL
           ORDER BY removed LIMIT max(0,
             (SELECT count(*) FROM space_writer WHERE space = ?1) - ?2))",
    )?
    .execute((space, MAX_WRITERS))?;
    Ok(())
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

/// How far what a writer wrote is known, or is settled: what their repo was at when it
/// was last heard of, and for one who was taken out all that is from before that, though
/// word of it may come only now. A server that was asleep brings it days later, and
/// nobody comes back by that.
///
/// If their server's clock is behind, they may be out for as long although they have
/// written again, and that is the lesser evil. Of a time that is still to come, by which
/// they were taken out while the clock here was ahead, nothing is made.
fn settled(
    conn: &Connection,
    space: i64,
    did: &str,
    now_micros: u64,
) -> Result<Option<Tid>, Error> {
    let row: Option<(i64, Option<i64>)> = conn
        .prepare_cached("SELECT repo_rev, removed FROM space_writer WHERE space = ?1 AND did = ?2")?
        .query_row((space, did), |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((repo_rev, removed)) = row else {
        return Ok(None);
    };
    let heard = rev_column(repo_rev)?;
    let past = |at: &i64| u64::try_from(*at).is_ok_and(|at| at <= now_micros);
    let removed = removed.filter(past).map(moment).transpose()?;
    Ok(removed.max(Some(heard)))
}

/// Whether a writer has been taken out since the space was at a revision. If
/// so, puts down the head that has come of its repo all the same, so that only
/// a later one brings it back.
fn out_since(
    tx: &Transaction<'_>,
    space: i64,
    did: &str,
    (repo_rev, data): (Tid, &[u8; 32]),
    since: Option<Tid>,
) -> Result<bool, Error> {
    let since = since.and_then(rev_value).unwrap_or(0);
    let out = tx
        .prepare_cached(
            "SELECT 1 FROM space_writer
             WHERE space = ?1 AND did = ?2 AND removed IS NOT NULL AND space_rev > ?3",
        )?
        .exists((space, did, since))?;
    if out {
        tx.prepare_cached(
            "UPDATE space_writer SET repo_rev = ?3, data = ?4
             WHERE space = ?1 AND did = ?2 AND repo_rev < ?3",
        )?
        .execute((space, did, rev_value(repo_rev), data.as_slice()))?;
    }
    Ok(out)
}

/// A space whose authority is an account here, with its policy, or without one
/// if it has been deleted.
fn hosted_row(
    conn: &Connection,
    space: SpaceRef<'_>,
) -> Result<Option<(i64, Option<Policy>)>, Error> {
    let found: Option<(i64, Option<String>)> = conn
        .prepare_cached("SELECT id, policy FROM space WHERE uri = ?1 AND host IS NOT NULL")?
        .query_row([space.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    found
        .map(|(id, policy)| Ok((id, policy.as_deref().map(policy_column).transpose()?)))
        .transpose()
}

impl Store {
    /// Puts a writer's new head in a space's set of writers, and moves the
    /// space's own revision on. One that had been taken out is in it again.
    ///
    /// Whether the writer may, and whether the head is new, is for the caller.
    /// `kept` is for one there is always room for: the authority itself.
    fn put_writer(
        &self,
        tx: &Transaction<'_>,
        space: i64,
        did: &str,
        kept: bool,
        (rev, data): (Tid, &[u8; 32]),
        now_micros: u64,
    ) -> Result<SpaceStep, SpaceError> {
        let rev = rev_value(rev).ok_or(Error::Corrupt("a revision out of range"))?;
        if !kept && settled(tx, space, did, now_micros)?.is_none() {
            make_room(tx, space, did, now_micros)?;
        }
        let step = self.next_step(tx, space, None, now_micros)?;
        let space_rev = rev_value(step.rev).ok_or(Error::Corrupt("a revision out of range"))?;
        keep_writer(tx, space, did, (rev, data), space_rev)?;
        Ok(step)
    }

    /// Takes a writer out of the set, inside the caller's transaction. `None`,
    /// and no change, if it is not in it.
    pub(super) fn take_out(
        &self,
        tx: &Transaction<'_>,
        space: i64,
        did: &str,
        now_micros: u64,
    ) -> Result<Option<SpaceStep>, SpaceError> {
        let there = tx
            .prepare_cached(
                "SELECT 1 FROM space_writer WHERE space = ?1 AND did = ?2 AND removed IS NULL",
            )?
            .exists((space, did))?;
        if !there {
            return Ok(None);
        }
        let step = self.next_step(tx, space, None, now_micros)?;
        tx.prepare_cached(
            "UPDATE space_writer SET space_rev = ?3, removed = ?4 WHERE space = ?1 AND did = ?2",
        )?
        .execute((space, did, rev_value(step.rev), micros(now_micros)?))?;
        Ok(Some(step))
    }

    /// Tells a space's own half of a commit to a repo in it, in the commit's
    /// own transaction, if that half is here. What it did is put in `done`.
    ///
    /// The authority is a writer whatever its policy, and before its account is
    /// active here as well. For anybody else the policy says; where it says to ask a managing app, that cannot be done
    /// here, and word stays owed: see [`Owed::Judge`](super::Owed::Judge). A
    /// writer that is refused, or there is no room for, is told nothing: the
    /// commit stands, nobody is owed word of it, and it is in no set of writers,
    /// as if another host had refused the notice.
    pub(super) fn note_writer(
        &self,
        tx: &Transaction<'_>,
        space: SpaceRef<'_>,
        did: &str,
        done: &mut SpaceCommitted,
        now_micros: u64,
    ) -> Result<(), SpaceError> {
        let authority = space.authority();
        let own = authority.as_str() == did;
        let here = hosted_row(tx, space)?;
        // An authority that is still on its way in is brought here with its own
        // spaces, and is among their writers from the start.
        let brought = own && matches!(here, Some((_, Some(_))));
        if !brought && !self.judged_here(tx, space)? {
            return Ok(());
        }
        if let Some((id, Some(policy))) = here {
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
                    let head = (done.rev, &done.data);
                    // The head is new whatever the set says: it was made here
                    // this moment.
                    done.step = match self.put_writer(tx, id, did, own, head, now_micros) {
                        Err(SpaceError::TooMany(_)) => None,
                        other => Some(other?),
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

    /// Takes the word of another host of a repo's new head, or that of a repo
    /// here which its commit could not settle: see
    /// [`Owed::Judge`](super::Owed::Judge). `None`, and no change, if it was
    /// known, or is older than what is.
    ///
    /// `judged` is the policy a managing app has been asked under and has said
    /// yes to. It must still be the space's ([`SpaceError::NotJudged`]); under
    /// a policy that asks no app it is not looked at.
    ///
    /// `space` is the space as it was read once the word had come, and before
    /// an app was asked. A writer that has been taken out stays out until it has
    /// written again: what it had written by then does not bring it back, whenever
    /// word of it comes.
    pub fn space_wrote(
        &self,
        space: &Hosted,
        judged: Option<&Policy>,
        did: Did<'_>,
        rev: Tid,
        data: &[u8; 32],
        now_micros: u64,
    ) -> Result<Option<SpaceStep>, SpaceError> {
        if rev.timestamp_micros() > now_micros.saturating_add(AHEAD_MICROS) {
            return Err(SpaceError::FutureRev);
        }
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        let policy = live(&tx, space)?;
        let authority = Did::new(&space.account.did)
            .map_err(|_| Error::Corrupt("an account's DID is not one"))?;
        let member = member(&tx, space.id, did.as_str())?;
        match policy.may(authority, Some(did), member, Access::Write) {
            Decision::No => return Err(SpaceError::MayNotWrite),
            Decision::AskManagingApp if judged != Some(&policy) => {
                return Err(SpaceError::NotJudged);
            }
            Decision::AskManagingApp | Decision::Yes => {}
        }
        let head = (rev, data);
        let step = if out_since(&tx, space.id, did.as_str(), head, space.rev)?
            || settled(&tx, space.id, did.as_str(), now_micros)? >= Some(rev)
        {
            None
        } else {
            let own = did == authority;
            Some(self.put_writer(&tx, space.id, did.as_str(), own, head, now_micros)?)
        };
        tx.commit()?;
        Ok(step)
    }

    /// Takes a writer out of a space's set of writers, whatever the policy
    /// says of it. `None` if it was not in it. It is back with its next write
    /// that the policy lets it make.
    pub fn space_writer_remove(
        &self,
        space: &Hosted,
        did: Did<'_>,
        now_micros: u64,
    ) -> Result<Option<SpaceStep>, SpaceError> {
        let mut step = None;
        self.change(&space.account, |tx| {
            live(tx, space)?;
            step = self.take_out(tx, space.id, did.as_str(), now_micros)?;
            Ok(super::Changed::default())
        })?;
        Ok(step)
    }

    /// A space's writers in the order in which each was last heard of, those
    /// taken out included, after a revision of the space, until `each` says no.
    pub fn space_writers(
        &self,
        space: &Hosted,
        after: Option<Tid>,
        each: &mut dyn FnMut(Writer) -> bool,
    ) -> Result<(), Error> {
        let after = match after {
            // One that cannot be kept is after every one that is.
            Some(after) => rev_value(after).unwrap_or(i64::MAX),
            None => -1,
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT did, repo_rev, data, space_rev, removed IS NOT NULL FROM space_writer
             WHERE space = ?1 AND space_rev > ?2 ORDER BY space_rev, did",
        )?;
        let mut found = stmt.query((space.id, after))?;
        while let Some(row) = found.next()? {
            let writer = Writer {
                did: row.get(0)?,
                repo_rev: rev_column(row.get(1)?)?,
                data: digest_column(row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?)?,
                space_rev: rev_column(row.get(3)?)?,
                removed: row.get(4)?,
            };
            if !each(writer) {
                break;
            }
        }
        Ok(())
    }

    /// Up to `most` of those whose servers are to be asked for news after a
    /// sleep, from after one of them on: the writers of every space here whose
    /// authority is active that are not active accounts here, and that have
    /// written in the last thirty days. A notice sent while this server slept
    /// may have been given up on, if whatever stands before it said that it was
    /// not there.
    ///
    /// They are those who are on the list of the space, or those who are not, by
    /// `listed`. Whoever is put on it between one question and the other is given
    /// by neither.
    ///
    /// Nothing while the power state lets nothing be written, since the news
    /// could not be kept.
    pub fn space_writers_elsewhere(
        &self,
        listed: bool,
        after: Option<&FarWriter>,
        now_micros: u64,
        most: usize,
    ) -> Result<Vec<FarWriter>, Error> {
        if !schema::present(&self.conn)? {
            return Ok(Vec::new());
        }
        match crate::power::open_for_writes(&self.conn) {
            Err(Error::WritesClosed) => return Ok(Vec::new()),
            other => other?,
        }
        let since = Tid::from_parts(now_micros.saturating_sub(ASK_AFTER_MICROS), 0)
            .and_then(rev_value)
            .ok_or(Error::Corrupt("a time out of range"))?;
        // From the set of writers outwards, by its key, so that each page
        // begins where the last one ended.
        let mut stmt = self.conn.prepare_cached(FAR_WRITERS)?;
        let (at, did) = after.map_or((0, ""), |last| (last.at, last.did.as_str()));
        let most = i64::try_from(most).unwrap_or(i64::MAX);
        let mut found = stmt.query((at, did, since, most, listed))?;
        let mut writers = Vec::new();
        while let Some(row) = found.next()? {
            writers.push(FarWriter {
                at: row.get(0)?,
                space: row.get(1)?,
                did: row.get(2)?,
                repo_rev: Some(rev_column(row.get(3)?)?),
            });
        }
        Ok(writers)
    }

    /// Up to `most` of those who are on the list of a space here as people who
    /// may write, that are not active accounts here and are not among its writers.
    /// Someone who first wrote while this server slept is one of them, and all that is
    /// known of them is that they are on the list. Of someone who was taken out of the
    /// writers it is known when, and how far their repo had come. In a space that a move brought
    /// it is known too when it was copied: whoever wrote before that and is not in the
    /// copy had been refused or taken out, and is not to come back by being asked.
    ///
    /// `luck` is any number, and another each time: it says with whom to begin, so
    /// that with more of them than are given each has a chance. No more than 2,000
    /// are looked at.
    ///
    /// Nothing while the power state lets nothing be written.
    pub fn space_members_unheard(&self, luck: u64, most: usize) -> Result<Vec<FarWriter>, Error> {
        let mut unheard = Vec::new();
        if !schema::present(&self.conn)? {
            return Ok(unheard);
        }
        match crate::power::open_for_writes(&self.conn) {
            Err(Error::WritesClosed) => return Ok(unheard),
            other => other?,
        }
        let Some((at, did)) = self.somebody_on_a_list(luck)? else {
            return Ok(unheard);
        };
        // To the end, and then from the beginning on as far as that.
        for from in [(at, did.as_str()), (0, "")] {
            let mut stmt = self.conn.prepare_cached(UNHEARD)?;
            let left = most.saturating_sub(unheard.len());
            let left = i64::try_from(left).unwrap_or(i64::MAX);
            let looked_at = i64::try_from(LOOKED_AT).unwrap_or(i64::MAX);
            let mut found = stmt.query((from.0, from.1, looked_at, left))?;
            while let Some(row) = found.next()? {
                let before = row.get::<_, Option<i64>>(3)?.map(before_copy).transpose()?;
                let known = row.get::<_, Option<i64>>(4)?.map(rev_column).transpose()?;
                let out = row.get::<_, Option<i64>>(5)?.map(moment).transpose()?;
                let one = FarWriter {
                    at: row.get(0)?,
                    space: row.get(1)?,
                    did: row.get(2)?,
                    repo_rev: before.max(known).max(out),
                };
                if from.0 == 0 && (one.at, one.did.as_str()) >= (at, did.as_str()) {
                    break;
                }
                unheard.push(one);
            }
        }
        Ok(unheard)
    }

    /// Somebody who is on the list of a space here, as the store's number for the
    /// space and their DID: by one half of `luck` one of the lists there are, and
    /// by the other anybody on it. So how long the other lists are takes nobody's
    /// chance, and neither do spaces that have none.
    fn somebody_on_a_list(&self, luck: u64) -> Result<Option<(i64, String)>, Error> {
        let one_of = |many: usize, luck: u64| {
            let many = u64::try_from(many).unwrap_or(u64::MAX).max(1);
            usize::try_from(luck % many).unwrap_or(0)
        };
        let mut lists: Vec<i64> = Vec::new();
        let mut next = self
            .conn
            .prepare_cached("SELECT min(space) FROM space_member WHERE space > ?1")?;
        while let Some(list) = next.query_row([lists.last().unwrap_or(&0)], |row| row.get(0))? {
            lists.push(list);
        }
        let Some(list) = lists.get(one_of(lists.len(), luck >> 32)) else {
            return Ok(None);
        };
        let long: i64 = self
            .conn
            .prepare_cached("SELECT count(*) FROM space_member WHERE space = ?1")?
            .query_row([list], |row| row.get(0))?;
        let place = one_of(usize::try_from(long).unwrap_or(1), luck & 0xffff_ffff);
        let did = self
            .conn
            .prepare_cached(
                "SELECT did FROM space_member WHERE space = ?1 ORDER BY did LIMIT 1 OFFSET ?2",
            )?
            .query_row((list, i64::try_from(place).unwrap_or(0)), |row| row.get(0))?;
        Ok(Some((*list, did)))
    }
}

/// See [`Store::space_writers_elsewhere`]. A space that has been deleted has no
/// writers.
const FAR_WRITERS: &str = "SELECT w.space, s.uri, w.did, w.repo_rev
     FROM space_writer w CROSS JOIN space s CROSS JOIN account h
     WHERE (w.space, w.did) > (?1, ?2) AND w.removed IS NULL AND w.repo_rev >= ?3
       AND s.id = w.space AND h.id = s.host AND h.status IS NULL
       AND NOT EXISTS (SELECT 1 FROM account a WHERE a.did = w.did AND a.status IS NULL)
       AND ?5 = EXISTS (SELECT 1 FROM space_member m WHERE m.space = w.space AND m.did = w.did)
     ORDER BY w.space, w.did LIMIT ?4";

/// What the repo of somebody elsewhere has to be past to be news in a space that
/// a move brought, if its set of writers says nothing of them. `since` is from
/// when on the copy of it may lack somebody, by this server's clock, and theirs
/// may be behind.
fn before_copy(since: i64) -> Result<Tid, Error> {
    let since = rev_column(since)?.timestamp_micros();
    Tid::from_parts(since.saturating_sub(AHEAD_MICROS), 0)
        .ok_or(Error::Corrupt("a time out of range"))
}

/// The last revision of a moment.
fn moment(micros: i64) -> Result<Tid, Error> {
    let micros = u64::try_from(micros).ok();
    let last = micros.and_then(|at| Tid::from_parts(at, 1023));
    last.ok_or(Error::Corrupt("a time out of range"))
}

/// See [`Store::space_members_unheard`]. Those who may only read count among
/// the ones that are looked at, or a long list of them would be read whole.
/// Whoever has been taken out of the writers is asked as well, since what they
/// wrote after that may have been said to nobody who is there to hear it now. Only what
/// is later is news, and not what they had written by then and nobody here had heard of:
/// nobody comes back by being asked. If the clock of their server is behind, they may be
/// out until they write again, and that is the lesser evil.
const UNHEARD: &str = "SELECT m.space, s.uri, m.did,
       (SELECT c.since FROM space_since c WHERE c.space = m.space),
       (SELECT w.repo_rev FROM space_writer w WHERE w.space = m.space AND w.did = m.did),
       (SELECT w.removed FROM space_writer w WHERE w.space = m.space AND w.did = m.did)
     FROM (SELECT space, did, write FROM space_member WHERE (space, did) >= (?1, ?2)
           ORDER BY space, did LIMIT ?3) m CROSS JOIN space s CROSS JOIN account h
     WHERE m.write = 1 AND s.id = m.space AND s.policy IS NOT NULL
       AND h.id = s.host AND h.status IS NULL
       AND NOT EXISTS (SELECT 1 FROM space_writer w
                       WHERE w.space = m.space AND w.did = m.did AND w.removed IS NULL)
       AND NOT EXISTS (SELECT 1 FROM account a WHERE a.did = m.did AND a.status IS NULL)
     LIMIT ?4";

impl Store {
    /// Those taken out of a space's set of writers, for an archive of it, the last
    /// of them first, as far as there is room in one.
    pub(super) fn all_taken_out(&self, space: i64) -> Result<AllTakenOut, Error> {
        let mut all = AllTakenOut::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT did, repo_rev, space_rev, removed FROM space_writer
             WHERE space = ?1 AND removed IS NOT NULL ORDER BY removed DESC, did",
        )?;
        let mut found = stmt.query([space])?;
        while let Some(row) = found.next()? {
            let did = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
            let one = TakenOut {
                did: Did::new(did).map_err(|_| Error::Corrupt("a writer's DID is not one"))?,
                repo_rev: rev_column(row.get(1)?)?,
                space_rev: rev_column(row.get(2)?)?,
                when: u64::try_from(row.get::<_, i64>(3)?)
                    .map_err(|_| Error::Corrupt("a time before 1970"))?,
            };
            if !all.add(&one) {
                break;
            }
        }
        Ok(all)
    }

    /// Who was taken out of a space's set of writers and has not come back, as far as
    /// that is known here, the last of them first.
    pub fn space_taken_out(&self, space: &Hosted, each: &mut dyn FnMut(&str)) -> Result<(), Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT did FROM space_writer WHERE space = ?1 AND removed IS NOT NULL
             ORDER BY removed DESC, did",
        )?;
        let mut found = stmt.query([space.id])?;
        while let Some(row) = found.next()? {
            each(row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?);
        }
        Ok(())
    }

    /// Whether someone is in a space's set of writers, and was not taken out
    /// of it.
    pub fn space_is_writer(&self, space: &Hosted, did: Did<'_>) -> Result<bool, Error> {
        let mut there = self.conn.prepare_cached(
            "SELECT 1 FROM space_writer WHERE space = ?1 AND did = ?2 AND removed IS NULL",
        )?;
        Ok(there.exists((space.id, did.as_str()))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of writers elsewhere starts where the last one ended, by the
    /// table's own key, and is not sorted.
    #[test]
    fn writers_elsewhere_are_found_from_where_the_last_page_ended() {
        let conn = Connection::open_in_memory().unwrap();
        crate::schema::prepare(&conn, true).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        schema::ensure(&tx).unwrap();
        let plan: Vec<String> = tx
            .prepare(&format!("EXPLAIN QUERY PLAN {FAR_WRITERS}"))
            .unwrap()
            .query_map((1, "did", 1, 10, true), |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan[0].starts_with("SEARCH w USING PRIMARY KEY ((space,did)>(?,?))"),
            "{plan:?}"
        );
        assert!(!plan.iter().any(|step| step.contains("TEMP B-TREE")));
    }

    /// Nor is anything of the lists sorted to find those who are unheard, or
    /// read before the place it begins at.
    #[test]
    fn those_unheard_are_found_from_where_it_is_begun() {
        let plan = schema::plan(UNHEARD).join(", ");
        let from = "SEARCH space_member USING PRIMARY KEY ((space,did)>(?,?))";
        assert!(plan.contains(from), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
}
