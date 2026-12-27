//! With which other server an account was last known to have the same in a
//! space, and what stood here and there then.
//!
//! A move looks at what is here of a space, at what the other server has of it,
//! and at this. What still is as it was then has not been changed since, and may
//! give way to what has been. That goes by digests and by nothing else: whoever
//! writes in a space, or makes the account active, has nothing to do here, since
//! what is there then has another digest by itself.
//!
//! The table is not of the module's version. It is made by the first thing that
//! writes in it, and whoever reads asks first whether it is there. So a store
//! that never moved an account has none, and a program from before it opens one
//! that has.

use super::repo::{after_collection, digest_column, empty_data, space_number, state, too_long};
use super::{Hosted, SpaceError, SpaceHead, meta, schema};
use crate::{Account, Error, Store, cid_column, rev_column, rev_value};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use solarpds_drisl::{Cid, Value};
use solarpds_space::meta::Entry;
use solarpds_space::{MEMBER_COLLECTION, Member, POLICY_COLLECTION, SetHash};
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::io::Read;

/// The table. Its columns are those of [`SameAt`]: settings is null for
/// [`Settings::Not`] and empty for [`Settings::Deleted`], and there_rev is 0 when
/// there was no repo there, and null like there when that is not known.
const TABLE: &str = "CREATE TABLE IF NOT EXISTS same_at (
    account   INTEGER NOT NULL,
    space     INTEGER NOT NULL,
    server    TEXT NOT NULL,
    went      INTEGER NOT NULL,
    settings  BLOB,
    here      BLOB NOT NULL,
    there_rev INTEGER,
    there     BLOB,
    PRIMARY KEY (account, space)
) STRICT, WITHOUT ROWID";

/// What a server has of a space besides the repos in it, if an account that is
/// the space's authority has it there: the policy and the members, by a digest
/// that is the same for the same of both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settings {
    /// None, and nothing is known of why: the space is somebody else's, or was
    /// never there, or has been let go of.
    Not,
    /// The account has deleted the space there.
    Deleted,
    /// The space is there, with these.
    Live([u8; 32]),
}

/// What an account had in a space when it was the same here and at another
/// server. Of a space there is one, for the server that it was last so with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameAt {
    /// The server's address, as the account's identity names it. Empty if an
    /// archive was taken in from somebody who did not say where it was from.
    pub server: String,
    /// Whether it went there from here, and did not come from there.
    pub went: bool,
    /// The space's settings, at both.
    pub settings: Settings,
    /// The digest here of what the account itself wrote: see
    /// [`Store::space_written_data`]. That of nothing if it had no repo in it, and
    /// [`ON_ITS_WAY`] while something else may have got there since.
    pub here: [u8; 32],
    /// Where the repo stood there, with its digest as that server gives it; the
    /// revision 0 and that of nothing if there was none. `None` while only the
    /// settings have come from there, or are about to go there if it went, and the
    /// repo is still to follow.
    pub there: Option<(Tid, [u8; 32])>,
}

/// What [`SameAt::here`] says from before something is sent to a server that has had
/// something of the space, until that is known to be there with its pictures. And so it
/// does once an account is active here with a repo that was still to come from there:
/// what is here was to give way to that, and is what there is by then. It is the digest
/// of nothing that can be here, so what was here before is not taken for known there.
pub const ON_ITS_WAY: [u8; 32] = [0; 32];

/// The digest of a repo in which nothing is, or which is not there at all: to
/// what was known of it before both are the same.
pub fn nothing_written() -> [u8; 32] {
    empty_data()
}

/// The digest of a space's settings, as it goes along.
struct Digest(SetHash);

impl Digest {
    /// Takes in the policy, under its own name, or a member under their DID,
    /// each as it is written here. What an archive has besides, which is not
    /// taken in with it, is in no digest.
    fn add(&mut self, name: &str, value: &Value) -> Result<(), Error> {
        let mut bytes = Vec::new();
        if !value.encode(&mut bytes) {
            return Err(Error::Corrupt("a space's settings cannot be written"));
        }
        self.0.add(name, &Cid::of_drisl(&bytes)).map_err(too_long)
    }
}

/// The digest of the settings that an archive of a space has: see
/// [`Store::space_meta_import`], which takes one in. It is read to its end, and
/// is whole if this is no error.
pub fn archive_settings(archive: &mut dyn Read) -> Result<[u8; 32], SpaceError> {
    let mut digest = Digest(SetHash::empty());
    meta::each_entry(archive, &mut |entry| {
        match entry {
            Entry::Policy(policy) => digest.add("policy", &policy.json())?,
            Entry::Member { did, member } => digest.add(&did, &member.record())?,
            Entry::Space(_) | Entry::TakenOut { .. } | Entry::Writer(_) | Entry::End => {}
        }
        Ok(())
    })?;
    Ok(digest.0.data())
}

/// Whether the table is there.
pub(super) fn present(conn: &Connection) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'same_at'")?
        .exists([])?)
}

/// Keeps what is the same by now, in the place of what was before.
pub(super) fn keep(
    tx: &Transaction<'_>,
    account: i64,
    space: i64,
    same: &SameAt,
) -> Result<(), Error> {
    tx.execute_batch(TABLE)?;
    let settings: Option<&[u8]> = match &same.settings {
        Settings::Not => None,
        Settings::Deleted => Some(&[]),
        Settings::Live(digest) => Some(digest),
    };
    let there = same.there.as_ref();
    tx.prepare_cached(
        "INSERT OR REPLACE INTO same_at
           (account, space, server, went, settings, here, there_rev, there)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?
    .execute((
        account,
        space,
        &same.server,
        same.went,
        settings,
        same.here.as_slice(),
        there.and_then(|(rev, _)| rev_value(*rev)),
        there.map(|(_, data)| data.as_slice()),
    ))?;
    Ok(())
}

/// Forgets what was known of a space.
pub(super) fn forget(tx: &Transaction<'_>, account: i64, space: SpaceRef<'_>) -> Result<(), Error> {
    if present(tx)? {
        tx.prepare_cached(
            "DELETE FROM same_at
             WHERE account = ?1 AND space = (SELECT id FROM space WHERE uri = ?2)",
        )?
        .execute((account, space.as_str()))?;
    }
    Ok(())
}

/// Has nothing here give way any more to a repo that was still to come when a move
/// into here stopped, in the transaction that makes the account active: see
/// [`ON_ITS_WAY`]. Whoever left the space as it is after all, or wrote in it, is asked
/// when both servers have something of it again.
pub(crate) fn none_to_follow(tx: &Transaction<'_>, account: i64) -> Result<(), Error> {
    if present(tx)? {
        tx.prepare_cached(
            "UPDATE same_at SET here = ?2
             WHERE account = ?1 AND went = 0 AND there_rev IS NULL",
        )?
        .execute((account, ON_ITS_WAY.as_slice()))?;
    }
    Ok(())
}

impl Store {
    /// With which server what the account has in a space was last the same, if
    /// that is known.
    pub fn space_same(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<Option<SameAt>, Error> {
        match self.kept(account, space)? {
            None => self.went_before(account, space),
            kept => Ok(kept),
        }
    }

    /// What a program from before this table is known to have sent along and
    /// nobody has changed since. Where to it did not keep, nor what was there
    /// then: that is for asking about it, and tells no change from another.
    fn went_before(&self, account: &Account, space: SpaceRef<'_>) -> Result<Option<SameAt>, Error> {
        if !schema::present(&self.conn)? {
            return Ok(None);
        }
        let went = self
            .conn
            .prepare_cached(
                "SELECT 1 FROM space_repo
                 WHERE account = ?1 AND space = (SELECT id FROM space WHERE uri = ?2)
                   AND source_rev = rev AND source_data = data",
            )?
            .exists((account.id, space.as_str()))?;
        if !went {
            return Ok(None);
        }
        Ok(Some(SameAt {
            server: String::new(),
            went,
            settings: self.space_settings(account, space)?,
            here: self.written_now(account, space)?,
            there: None,
        }))
    }

    /// What the table has of a space.
    fn kept(&self, account: &Account, space: SpaceRef<'_>) -> Result<Option<SameAt>, Error> {
        if !present(&self.conn)? {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT server, went, settings, here, there_rev, there FROM same_at
             WHERE account = ?1 AND space = (SELECT id FROM space WHERE uri = ?2)",
        )?;
        let mut found = stmt.query((account.id, space.as_str()))?;
        let Some(row) = found.next()? else {
            return Ok(None);
        };
        let digest = |column: usize| -> Result<Option<[u8; 32]>, Error> {
            let bytes: Option<Vec<u8>> = row.get(column)?;
            bytes.as_deref().map(digest_column).transpose()
        };
        let settings: Option<Vec<u8>> = row.get(2)?;
        let rev: Option<i64> = row.get(4)?;
        Ok(Some(SameAt {
            server: row.get(0)?,
            went: row.get(1)?,
            settings: match settings.as_deref() {
                None => Settings::Not,
                Some([]) => Settings::Deleted,
                Some(digest) => Settings::Live(digest_column(digest)?),
            },
            here: digest(3)?.unwrap_or_else(empty_data),
            there: rev.map(rev_column).transpose()?.zip(digest(5)?),
        }))
    }

    /// Keeps that what is here of a space is now the same at another server. That
    /// is refused with [`SpaceError::Overtaken`] if what is here is not what
    /// `same` says it is, since it was looked at.
    pub fn space_same_keep(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        same: &SameAt,
    ) -> Result<(), SpaceError> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        schema::ensure(&tx)?;
        let now = (
            self.space_settings(account, space)?,
            self.written_now(account, space)?,
        );
        if now != (same.settings, same.here) {
            return Err(SpaceError::Overtaken);
        }
        keep(&tx, account.id, space_number(&tx, space)?, same)?;
        tx.commit()?;
        Ok(())
    }

    /// Keeps that what is here of a space is about to go to the server that it was
    /// last the same at: see [`ON_ITS_WAY`]. That server may have it from then on
    /// without this store hearing so, as when the program is stopped. What stood
    /// there is as well known as it was.
    pub fn space_same_going(&self, account: &Account, space: SpaceRef<'_>) -> Result<(), Error> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if present(&tx)? {
            tx.prepare_cached(
                "UPDATE same_at SET here = ?3
                 WHERE account = ?1 AND space = (SELECT id FROM space WHERE uri = ?2)",
            )?
            .execute((account.id, space.as_str(), ON_ITS_WAY.as_slice()))?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Has it known that the settings of a space of the account's own have been given to
    /// somebody as they are here now, who may take them to any server. If they are not
    /// those that a server was last the same with, then what it has is not known any more:
    /// it may be these, or what has been made of them there.
    pub fn space_settings_given(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<(), Error> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if present(&tx)?
            && let Settings::Live(now) = self.space_settings(account, space)?
        {
            tx.prepare_cached(
                "UPDATE same_at SET settings = NULL
                 WHERE account = ?1 AND space = (SELECT id FROM space WHERE uri = ?2)
                   AND settings <> ?3",
            )?
            .execute((account.id, space.as_str(), now.as_slice()))?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The settings of a space of the account's own, as they are here.
    pub fn space_settings(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<Settings, Error> {
        if space.authority().as_str() != account.did {
            return Ok(Settings::Not);
        }
        let Some(hosted) = self.hosted_space(space)? else {
            return Ok(Settings::Not);
        };
        let Some(policy) = hosted.policy() else {
            return Ok(Settings::Deleted);
        };
        let mut digest = Digest(SetHash::empty());
        digest.add("policy", &policy.json())?;
        self.digest_members(&hosted, &mut digest)?;
        Ok(Settings::Live(digest.0.data()))
    }

    /// Takes in every member of a space.
    fn digest_members(&self, space: &Hosted, digest: &mut Digest) -> Result<(), Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT did, read, write FROM space_member WHERE space = ?1")?;
        let mut found = stmt.query([space.id])?;
        while let Some(row) = found.next()? {
            let did = super::read::text_at(row, 0)?;
            let did = Did::new(did).map_err(|_| Error::Corrupt("a member's DID is not one"))?;
            let member = Member {
                read: row.get(1)?,
                write: row.get(2)?,
            };
            digest.add(did.as_str(), &member.record())?;
        }
        Ok(())
    }

    /// The digest of what is in a repo but for the records that only a server
    /// itself writes, of the policy and the members of a space. Two servers have
    /// the same from an account if they agree on that, however each of them
    /// writes the others. It is that of the repo when there are none of those.
    pub fn space_written_data(&self, head: &SpaceHead) -> Result<[u8; 32], Error> {
        let mut hash = state(&self.conn, head.rows)?;
        for collection in [POLICY_COLLECTION, MEMBER_COLLECTION] {
            let mut stmt = self.conn.prepare_cached(
                "SELECT path, cid FROM space_record
                 WHERE repo = ?1 AND path >= ?2 AND path < ?3",
            )?;
            let mut found = stmt.query((head.rows, collection, after_collection(collection)))?;
            while let Some(row) = found.next()? {
                let cid = cid_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?;
                hash.remove(super::read::text_at(row, 0)?, &cid)
                    .map_err(too_long)?;
            }
        }
        Ok(hash.data())
    }

    /// The same of what the account has in a space at this moment, in the
    /// caller's transaction, if it has one.
    pub(super) fn written_now(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<[u8; 32], Error> {
        match self.space_head(account, space)? {
            Some(head) => self.space_written_data(&head),
            None => Ok(empty_data()),
        }
    }

    /// Every space of which there is anything here that is the account's, or of
    /// which it is known what there was, by their references in order: those it
    /// has a repo in, its own that are here, those of them that it has deleted,
    /// and those that were the same at another server once. What somebody else
    /// here keeps is among them only for the account's repo in it.
    pub fn spaces_here(&self, account: &Account, each: &mut dyn FnMut(&str)) -> Result<(), Error> {
        if !schema::present(&self.conn)? {
            return Ok(());
        }
        let known = if present(&self.conn)? {
            "UNION SELECT space FROM same_at WHERE account = ?1"
        } else {
            ""
        };
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT uri FROM space WHERE id IN (
               SELECT space FROM space_repo WHERE account = ?1
               UNION SELECT id FROM space WHERE host = ?1 {known})
             ORDER BY uri"
        ))?;
        let mut found = stmt.query([account.id])?;
        while let Some(row) = found.next()? {
            each(super::read::text_at(row, 0)?);
        }
        Ok(())
    }
}
