//! An account's public repo and its preferences at another server, held against
//! what is here.
//!
//! An account that moves away takes its repo along, in the place of whatever the
//! new server has of it from before. That may be more than an old copy: posts
//! that were written there after the account had left, or after it had come here.
//! [`Store::compare_repo`] says which records those are, by what is kept here of
//! what both servers had when they were last known to have the same.
//!
//! What is kept is a [`Mark`] for each record, of eight bytes, and where the repo
//! stood there. A record that is there and has no mark was written there since, and
//! one that is here and has none was written here. So whoever writes a record has
//! nothing to do for this, and nothing goes by a clock.
//!
//! As with [`crate::space::SameAt`], the table is made by the first thing that
//! writes in it, and whoever reads asks first whether it is there: a store that
//! never moved an account has none, and a program from before it opens one that
//! has.

use crate::import::{PARK, Parked, REPETITION_SLACK, Staging, park};
use crate::{Account, Error, ImportError, Store, cid_column, rev_column, rev_value};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use solarpds_drisl::{Cid, Value};
use solarpds_mst::{BlockStore, Error as TreeError, Visit, WalkOptions, walk};
use solarpds_repo::Commit;
use solarpds_syntax::{RepoPath, Tid};
use std::io::Read;

/// The table, with a row for each server that an account was at: where the repo stood
/// there and the marks of what both had then, the commit that was last sent there and
/// the marks of what it had, and the digest of the preferences that both had.
///
/// The one of [`ANY`] is for the repo that was last taken in here, with its commit, that
/// one's revision and its marks where the others have what was sent. Its `there_commit` is
/// the same commit once it is known which server that repo came from. Its preferences are
/// those that were brought here from another server, until it is known which that is, or
/// were sent to one that has not answered.
const TABLE: &str = "CREATE TABLE IF NOT EXISTS elsewhere (
    account      INTEGER NOT NULL,
    server       TEXT NOT NULL,
    there_commit BLOB,
    there_rev    INTEGER,
    had          BLOB,
    sent_commit  BLOB,
    sent         BLOB,
    preferences  BLOB,
    PRIMARY KEY (account, server)
) STRICT";

/// What stands for a server in the row of the repo that was last taken in. A server that
/// takes one in is not told where it comes from, and whichever stands at that commit has
/// just that.
const ANY: &str = "";

/// A preference that a server adds to those it gives out, and that nobody puts:
/// how old the account's owner is by today's date. It changes by itself.
const WORKED_OUT: &str = "app.bsky.actor.defs#declaredAgePref";

/// What a record is known by, with its name: the end of a hash of the two. That two of
/// some hundred thousand have the same is as good as impossible.
type Mark = [u8; 8];

/// The mark of a record.
fn mark(collection: &str, rkey: &str, cid: &[u8]) -> Mark {
    let all = [collection.as_bytes(), b"/", rkey.as_bytes(), cid].concat();
    let end = Cid::of_raw(&all).as_bytes().last_chunk().copied();
    end.unwrap_or_default()
}

/// The same of one whose collection, record key and CID are the first in this row.
fn mark_in(row: &Row<'_>) -> Result<Mark, Error> {
    let text = |at| row.get_ref(at)?.as_str().map_err(rusqlite::Error::from);
    let cid = row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
    Ok(mark(text(0)?, text(1)?, cid))
}

/// The marks of all that an account has here, in their order.
fn marks_here(conn: &Connection, account: i64) -> Result<Vec<Mark>, Error> {
    let mut stmt =
        conn.prepare_cached("SELECT collection, rkey, cid FROM main.record WHERE account = ?1")?;
    let mut rows = stmt.query([account])?;
    let mut marks = Vec::new();
    while let Some(row) = rows.next()? {
        marks.push(mark_in(row)?);
    }
    marks.sort_unstable();
    Ok(marks)
}

/// Where a repo stands: its commit, and the revision that the server which has it
/// goes by. That can be another than the one in the commit, of a repo that it took
/// in from elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stand {
    /// The commit.
    pub commit: Cid,
    /// The revision.
    pub rev: Tid,
}

/// What is known here of an account's repo and preferences at another server, but for
/// the marks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Elsewhere {
    /// Where the repo stood there when all that it had was known here.
    pub there: Option<Stand>,
    /// The commit of the repo here when it was last sent there, from before it was
    /// sent: whether it arrived is not known by this alone.
    pub sent: Option<Cid>,
    /// The preferences that both had, by [`preferences_digest`].
    pub preferences: Option<Cid>,
    /// Those that came here since from a server that did not say which it is, when the
    /// account was brought home. This server had them if it was that one. Or those that were
    /// about to be sent to one, and may have got there.
    pub given: Option<Cid>,
}

/// What can be told of a repo at another server by where it stands there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    /// All that it has there is known here: nothing has been written there since.
    Nothing,
    /// Something may have been, since this revision there.
    Changed(Tid),
    /// It was never known where it stands there, or it stands earlier than it did: that
    /// server was put back to a copy, or its clock was.
    Unknown,
}

/// A digest of a list of preferences, the same for two that say the same: in
/// whatever order they are, and leaving out what a server works out by itself.
/// `None` if there are none in it.
pub fn preferences_digest(list: &[Value]) -> Option<Cid> {
    let mut each = Vec::new();
    for one in list {
        let mut bytes = Vec::new();
        if one.get("$type") != Some(&Value::Text(WORKED_OUT.into())) && one.encode(&mut bytes) {
            // All are of one length, so that no two lists run into one.
            each.push(*Cid::of_drisl(&bytes).as_bytes());
        }
    }
    each.sort_unstable();
    (!each.is_empty()).then(|| Cid::of_drisl(&each.concat()))
}

/// How a record at another server is not as it is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Differs {
    /// It is there and not here, and was written there since both had the same. It may be
    /// new, or one that was changed there and deleted here.
    New = 1,
    /// It was changed there since, and not here.
    Changed = 2,
    /// It was deleted there since, and is here as it was.
    Deleted = 3,
    /// It is there and not here, and why cannot be told: it was written there, or
    /// deleted here.
    Only = 4,
    /// It is at both and not the same, and has been changed at both or at a server
    /// that cannot be told.
    Both = 5,
    /// It is here and not there, and why cannot be told: it was written here, or deleted
    /// there. Or the repo there was made anew.
    OnlyHere = 6,
}

/// A record that is not at another server as it is here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    /// Its collection.
    pub collection: String,
    /// Its record key.
    pub rkey: String,
    /// What it is there, if it is there.
    pub there: Option<Cid>,
    /// What it is here, if it is here.
    pub here: Option<Cid>,
}

/// A repo at another server, held against the one here. It takes room beside the
/// store for as long as it is kept, and nothing can be imported meanwhile.
pub struct Compared<'s> {
    /// Its blocks, and what was found.
    staging: Staging<'s>,
    /// The account here.
    account: i64,
    /// The server.
    server: String,
    /// Where the repo stands there.
    now: Stand,
    /// How many records there are in it.
    pub records: u64,
}

/// The tables beside the blocks: the records there, and which of them are known here;
/// the blocks that are new there; and what differs.
const BESIDE: &str = "
CREATE TABLE staging.theirs (
    collection TEXT NOT NULL,
    rkey       TEXT NOT NULL,
    cid        BLOB NOT NULL,
    known      INTEGER NOT NULL,
    PRIMARY KEY (collection, rkey)
) STRICT, WITHOUT ROWID;
CREATE TABLE staging.fresh (cid BLOB PRIMARY KEY, size INTEGER NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE staging.differs (
    how        INTEGER NOT NULL,
    collection TEXT NOT NULL,
    rkey       TEXT NOT NULL,
    there      BLOB,
    here       BLOB,
    PRIMARY KEY (how, collection, rkey)
) STRICT, WITHOUT ROWID;
";

/// Those that are here as they are there are known, whatever was known before.
const SAME: &str = "
UPDATE staging.theirs AS t SET known = 1 WHERE EXISTS (
    SELECT 1 FROM main.record r WHERE r.account = ?1
        AND r.collection = t.collection AND r.rkey = t.rkey AND r.cid = t.cid)";

/// The records there that are not known here, each with what is here under its name, and
/// whether that server gave it as new.
const NOT_KNOWN: &str = "
SELECT t.collection, t.rkey, r.cid, t.cid,
    EXISTS (SELECT 1 FROM staging.fresh f WHERE f.cid = t.cid)
FROM staging.theirs t LEFT JOIN main.record r
    ON r.account = ?1 AND r.collection = t.collection AND r.rkey = t.rkey
WHERE NOT t.known";

/// The records here that are not there.
const NOT_THERE: &str = "
SELECT r.collection, r.rkey, r.cid, NULL FROM main.record r
WHERE r.account = ?1 AND NOT EXISTS (
    SELECT 1 FROM staging.theirs t WHERE t.collection = r.collection AND t.rkey = r.rkey)";

/// Whether the table is there.
fn present(conn: &Connection) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'elsewhere'")?
        .exists([])?)
}

/// Whether all that an account has here is known to have been at the server with this address
/// as well, or at `any`, and a repo of this revision is no older than what was here and there.
pub(crate) fn had_all(
    conn: &Connection,
    account: i64,
    server: Option<&str>,
    any: bool,
    rev: i64,
) -> Result<bool, Error> {
    // An address is kept as `address` of the server's crate writes it.
    Ok(present(conn)?
        && conn
            .prepare_cached(
                "SELECT 1 FROM elsewhere e JOIN account a ON a.id = e.account
                 WHERE a.id = ?1 AND (?4 OR e.server = lower(rtrim(?2, '/'))) AND e.server <> ''
                     AND max(a.rev, ifnull(e.there_rev, 0)) <= ?3
                     AND (e.there_commit = a.commit_cid
                         OR (e.sent_commit = a.commit_cid AND e.had = e.sent))",
            )?
            .exists((account, server, rev, any))?)
}

/// Sees that there is a row for what is known of an account at a server.
fn row(tx: &Transaction<'_>, account: i64, server: &str) -> Result<(), Error> {
    tx.execute_batch(TABLE)?;
    tx.prepare_cached(
        "INSERT INTO elsewhere (account, server) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
    )?
    .execute((account, server))?;
    Ok(())
}

/// Notes in the transaction that takes in a repo, in the place of what an account had
/// here, what came. The server that it came from still stands at this commit, and is
/// asked for nothing that way when the account goes back there: see
/// [`Store::stands_elsewhere`].
pub(crate) fn taken_in(
    tx: &Transaction<'_>,
    account: i64,
    commit: &Cid,
    rev: Tid,
) -> Result<(), Error> {
    keep_sent(tx, account, ANY, commit.as_bytes())?;
    tx.prepare_cached(
        "UPDATE elsewhere SET there_commit = NULL, there_rev = ?3
         WHERE account = ?1 AND server = ?2",
    )?
    .execute((account, ANY, rev_value(rev)))?;
    Ok(())
}

/// Notes that the server the repo came from that was last taken in is known, if it came
/// from one that stands at this commit.
fn came_from(conn: &Connection, account: i64, commit: &Cid) -> Result<(), Error> {
    conn.prepare_cached(
        "UPDATE elsewhere SET there_commit = sent_commit
         WHERE account = ?1 AND server = ?2 AND sent_commit = ?3",
    )?
    .execute((account, ANY, commit.as_bytes()))?;
    Ok(())
}

/// The revision of the repo that was last taken in, if it is not known which server it
/// came from.
fn from_somewhere(conn: &Connection, account: i64) -> Result<Option<Tid>, Error> {
    if !present(conn)? {
        return Ok(None);
    }
    let rev: Option<Option<i64>> = conn
        .prepare_cached(
            "SELECT there_rev FROM elsewhere
             WHERE account = ?1 AND server = ?2 AND there_commit IS NULL",
        )?
        .query_row((account, ANY), |row| row.get(0))
        .optional()?;
    rev.flatten().map(rev_column).transpose()
}

/// Notes in the transaction that saves the preferences which an account had at another
/// server that some server has these.
pub(crate) fn given_preferences(
    tx: &Transaction<'_>,
    account: i64,
    bytes: &[u8],
) -> Result<(), Error> {
    row(tx, account, ANY)?;
    keep_preferences(tx, account, ANY, digest_of(bytes))
}

/// The digest of preferences as they are kept.
fn digest_of(bytes: &[u8]) -> Option<Cid> {
    match Value::decode(bytes) {
        Ok(Value::Array(list)) => preferences_digest(&list),
        _ => None,
    }
}

/// The digest of the preferences that an account has at this moment.
pub(crate) fn preferences_now(conn: &Connection, account: i64) -> Result<Option<Cid>, Error> {
    let bytes: Option<Vec<u8>> = conn
        .prepare_cached("SELECT bytes FROM preference WHERE account = ?1")?
        .query_row([account], |row| row.get(0))
        .optional()?;
    Ok(bytes.as_deref().and_then(digest_of))
}

/// Keeps a digest of preferences in an account's row for a server.
fn keep_preferences(
    tx: &Transaction<'_>,
    account: i64,
    server: &str,
    digest: Option<Cid>,
) -> Result<(), Error> {
    tx.prepare_cached("UPDATE elsewhere SET preferences = ?3 WHERE account = ?1 AND server = ?2")?
        .execute((account, server, digest.map(|it| *it.as_bytes())))?;
    Ok(())
}

/// Keeps what an account has here, at this commit, as what a server may have.
fn keep_sent(tx: &Transaction<'_>, account: i64, server: &str, commit: &[u8]) -> Result<(), Error> {
    row(tx, account, server)?;
    let marks = marks_here(tx, account)?;
    tx.prepare_cached(
        "UPDATE elsewhere SET sent_commit = ?3, sent = ?4 WHERE account = ?1 AND server = ?2",
    )?
    .execute((account, server, commit, marks.as_flattened()))?;
    Ok(())
}

/// The marks in a column of an account's row for a server.
fn marks(conn: &Connection, column: &str, account: i64, server: &str) -> Result<Vec<Mark>, Error> {
    if !present(conn)? {
        return Ok(Vec::new());
    }
    let sql = format!("SELECT {column} FROM elsewhere WHERE account = ?1 AND server = ?2");
    let marks: Option<Option<Vec<u8>>> = conn
        .prepare_cached(&sql)?
        .query_row((account, server), |row| row.get(0))
        .optional()?;
    let marks = marks.flatten().unwrap_or_default();
    Ok(marks.as_chunks().0.to_vec())
}

/// Keeps these marks as those of what a server has, and where the repo stands there if
/// they are of all that is there. What was sent is then told by them.
fn keep_had(
    tx: &Transaction<'_>,
    account: i64,
    server: &str,
    now: Option<Stand>,
    had: &[Mark],
) -> Result<(), Error> {
    row(tx, account, server)?;
    tx.prepare_cached("UPDATE elsewhere SET had = ?3 WHERE account = ?1 AND server = ?2")?
        .execute((account, server, had.as_flattened()))?;
    if let Some(now) = now {
        tx.prepare_cached(
            "UPDATE elsewhere SET there_commit = ?3, there_rev = ?4, sent_commit = NULL, sent = NULL
             WHERE account = ?1 AND server = ?2",
        )?
        .execute((account, server, now.commit.as_bytes(), rev_value(now.rev)))?;
    }
    Ok(())
}

/// The commit that an account's repo here stands at.
fn commit_here(conn: &Connection, account: i64) -> Result<Vec<u8>, Error> {
    Ok(conn
        .prepare_cached("SELECT commit_cid FROM account WHERE id = ?1")?
        .query_row([account], |row| row.get(0))?)
}

/// Where a repo stands, from its two columns.
fn stand(commit: Option<Vec<u8>>, rev: Option<i64>) -> Result<Option<Stand>, Error> {
    let (Some(commit), Some(rev)) = (commit, rev) else {
        return Ok(None);
    };
    Ok(Some(Stand {
        commit: cid_column(&commit)?,
        rev: rev_column(rev)?,
    }))
}

impl Store {
    /// What is known of an account's repo and preferences at the server that has
    /// this address: nothing, if nothing is kept. Of a server without one nothing is
    /// ever kept.
    pub fn elsewhere(&self, account: &Account, server: &str) -> Result<Elsewhere, Error> {
        let mut known = Elsewhere::default();
        if !present(&self.conn)? {
            return Ok(known);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT there_commit, there_rev, sent_commit, preferences, server
             FROM elsewhere WHERE account = ?1 AND server IN (?2, ?3)",
        )?;
        let mut rows = stmt.query((account.id, server, ANY))?;
        while let Some(row) = rows.next()? {
            let cid = |at| -> Result<Option<Cid>, Error> {
                let bytes: Option<Vec<u8>> = row.get(at)?;
                bytes.as_deref().map(cid_column).transpose()
            };
            let of: String = row.get(4)?;
            if of == ANY {
                known.given = cid(3)?;
            }
            if of == server {
                known.sent = cid(2)?;
            }
            // Of a server without an address no more than that is known.
            if of == server && of != ANY {
                known.there = stand(row.get(0)?, row.get(1)?)?;
                known.preferences = cid(3)?;
            }
        }
        Ok(known)
    }

    /// Does something with the table in one transaction, for a server that has an address.
    fn noting(
        &self,
        server: &str,
        note: impl FnOnce(&Transaction<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if server.is_empty() {
            return Ok(());
        }
        // It reads before it writes, and one that does waits for no other writer unless
        // it says from the start that it will write.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        tx.execute_batch(TABLE)?;
        note(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Lets go of all that is known of a server.
    pub fn forget_elsewhere(&self, account: &Account, server: &str) -> Result<(), Error> {
        self.noting(server, |tx| {
            tx.execute(
                "DELETE FROM elsewhere WHERE account = ?1 AND server = ?2",
                (account.id, server),
            )?;
            Ok(())
        })
    }

    /// Keeps the digest of the preferences that both have by now. Whatever the account was
    /// given before that is no news any more.
    pub fn same_preferences_elsewhere(
        &self,
        account: &Account,
        server: &str,
        digest: Option<Cid>,
    ) -> Result<(), Error> {
        self.noting(server, |tx| {
            row(tx, account.id, server)?;
            keep_preferences(tx, account.id, server, digest)?;
            keep_preferences(tx, account.id, ANY, None)
        })
    }

    /// Keeps the digest of preferences before they are sent to a server that has those of
    /// `there` until then, which may go. Whichever of the two it has afterwards is known.
    pub fn sending_preferences_elsewhere(
        &self,
        account: &Account,
        server: &str,
        there: Option<Cid>,
        digest: Option<Cid>,
    ) -> Result<(), Error> {
        self.noting(server, |tx| {
            row(tx, account.id, server)?;
            row(tx, account.id, ANY)?;
            keep_preferences(tx, account.id, server, there)?;
            keep_preferences(tx, account.id, ANY, digest)
        })
    }

    /// Keeps what the repo here has, before it is sent to a server, and gives its commit.
    /// If that server says so, or stands at it later, it did arrive.
    pub fn sending_elsewhere(&self, account: &Account, server: &str) -> Result<Cid, Error> {
        let commit = commit_here(&self.conn, account.id)?;
        self.noting(server, |tx| keep_sent(tx, account.id, server, &commit))?;
        cid_column(&commit)
    }

    /// Notes that what was last sent to a server is there, because it said so. Where the
    /// repo stands there by then is not known by that alone.
    pub fn arrived_elsewhere(&self, account: &Account, server: &str) -> Result<(), Error> {
        self.noting(server, |tx| {
            tx.execute(
                "UPDATE elsewhere SET had = sent
                 WHERE account = ?1 AND server = ?2 AND sent IS NOT NULL",
                (account.id, server),
            )?;
            Ok(())
        })
    }

    /// What can be told by where the repo stands at a server now. If it is a commit that
    /// is known, all that it has there is, and that is kept: it is the one here, or was
    /// sent there, or was taken in here from there.
    pub fn stands_elsewhere(
        &self,
        account: &Account,
        server: &str,
        now: Stand,
    ) -> Result<Since, Error> {
        let known = self.elsewhere(account, server)?;
        if known.there.is_some_and(|it| it.commit == now.commit) {
            if from_somewhere(&self.conn, account.id)?.is_some() {
                self.noting(server, |tx| came_from(tx, account.id, &now.commit))?;
            }
            return Ok(Since::Nothing);
        }
        let had = if known.sent == Some(now.commit) {
            marks(&self.conn, "sent", account.id, server)?
        } else if self.elsewhere(account, ANY)?.sent == Some(now.commit) {
            marks(&self.conn, "sent", account.id, ANY)?
        } else if commit_here(&self.conn, account.id)? == now.commit.as_bytes() {
            marks_here(&self.conn, account.id)?
        } else {
            return Ok(match known.there {
                Some(there) if there.rev < now.rev => Since::Changed(there.rev),
                _ => Since::Unknown,
            });
        };
        self.noting(server, |tx| {
            keep_had(tx, account.id, server, Some(now), &had)?;
            came_from(tx, account.id, &now.commit)
        })?;
        Ok(Since::Nothing)
    }

    /// Holds the repo that another server has of an account, as a CAR file from
    /// there, against the one here. `now` is where it stands there. Nothing in the
    /// store is changed.
    ///
    /// `new` is what that server gives as new since the revision in
    /// [`Since::Changed`]. Without it nothing is said to have been written there since:
    /// a server that was put back to a copy has older records, which look the same.
    ///
    /// Every block is checked against its hash, and the commit is the account's. Whether
    /// it is signed as the account's identity says is not looked at: what was written
    /// at a server that the directory no longer names may be signed with a key that
    /// it never named.
    pub fn compare_repo(
        &self,
        account: &Account,
        server: &str,
        now: Stand,
        theirs: &mut dyn Read,
        new: Option<&mut dyn Read>,
    ) -> Result<Compared<'_>, ImportError> {
        let staging = Staging::attach(&self.conn, &self.path, self.cache_kib, BESIDE)?;
        let parked = park(&self.conn, theirs, PARK)?;
        let root = parked.root;
        let mut roots = vec![root];
        if let Some(new) = new {
            let sql = "INSERT OR IGNORE INTO staging.fresh (cid, size) VALUES (?1, length(?2))";
            roots.push(park(&self.conn, new, sql)?.root);
        }
        if roots.iter().any(|root| *root != now.commit) {
            return Err(ImportError::Changed);
        }
        let mut commit = Vec::new();
        if !Parked::new(&self.conn)?.get(&root, &mut commit)? {
            return Err(ImportError::MissingCommit(root));
        }
        let commit = Commit::decode(&commit).map_err(ImportError::Commit)?;
        if commit.did != account.did {
            return Err(ImportError::WrongDid { found: commit.did });
        }
        // All of what is here in one transaction, so that it is of one moment.
        let tx = self.conn.unchecked_transaction()?;
        let id = account.id;
        let there = self.elsewhere(account, server)?.there;
        // What stands earlier than it did has not had anything deleted for that.
        let back = there.is_some_and(|there| there.rev >= now.rev);
        // A later repo of that server's may have been taken in here than the one that is
        // known, by a program that did not say where it came from.
        let later = match (there, from_somewhere(&tx, id)?) {
            (Some(there), Some(rev)) => !back && rev > there.rev,
            _ => false,
        };
        // What was here once and is not any more was deleted or changed here. Of the repo
        // that was last taken in that goes for whichever server it came from, but where it
        // is known what this one had, whatever is not among that was written there since,
        // though it was here before that.
        let had = marks(&tx, "had", id, server)?;
        let sent = marks(&tx, "sent", id, server)?;
        let came = if there.is_none() || back || later {
            marks(&tx, "sent", id, ANY)?
        } else {
            Vec::new()
        };
        // A tree node has of each name only what the one before it does not begin with, so
        // a small file can have very long ones.
        let room = parked
            .bytes
            .saturating_mul(4)
            .saturating_add(REPETITION_SLACK);
        let records = self.list_theirs(&commit.data, room, &|mark| {
            [&had, &sent, &came]
                .iter()
                .any(|it| it.binary_search(mark).is_ok())
        })?;
        tx.execute(SAME, [id])?;
        let was_there = |mark: Mark| !back && had.binary_search(&mark).is_ok();

        let mut insert = tx.prepare(
            "INSERT INTO staging.differs (how, collection, rkey, here, there)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        let mut put = |how: Differs, row: &Row<'_>, there: Option<&[u8]>| -> Result<(), Error> {
            let text = |at| row.get_ref(at)?.as_str().map_err(rusqlite::Error::from);
            let here = row.get_ref(2)?.as_blob_or_null();
            let here = here.map_err(rusqlite::Error::from)?;
            insert.execute((how as i64, text(0)?, text(1)?, here, there))?;
            Ok(())
        };
        let mut stmt = tx.prepare(NOT_KNOWN)?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let here: Option<Vec<u8>> = row.get(2)?;
            let how = match (here, row.get(4)?) {
                (None, true) => Differs::New,
                (None, false) => Differs::Only,
                (Some(_), true) if was_there(mark_in(row)?) => Differs::Changed,
                (Some(_), _) => Differs::Both,
            };
            let there: Vec<u8> = row.get(3)?;
            put(how, row, Some(&there))?;
        }
        drop(rows);
        drop(stmt);
        let mut stmt = tx.prepare(NOT_THERE)?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let mark = mark_in(row)?;
            let was_there = was_there(mark);
            // It was sent, and is not known to have arrived: where there is nothing at all, it
            // did not. Or it came home, and is not known to have come from there.
            let may_have_been = (records != 0 && sent.binary_search(&mark).is_ok())
                || (later && came.binary_search(&mark).is_ok());
            // One that has nothing in it may have been made anew, or all of it may have
            // been deleted.
            if was_there && records != 0 {
                put(Differs::Deleted, row, None)?;
            } else if was_there || may_have_been || (records != 0 && (there.is_none() || back)) {
                put(Differs::OnlyHere, row, None)?;
            }
        }
        drop(rows);
        drop(stmt);
        drop(insert);
        tx.commit()?;
        Ok(Compared {
            staging,
            account: id,
            server: server.to_owned(),
            now,
            records,
        })
    }

    /// Lists every record in the tree that is parked under this root, with whether it is
    /// `known`, and says how many they are. Their names may take up `room` in bytes.
    fn list_theirs(
        &self,
        root: &Cid,
        mut room: u64,
        known: &dyn Fn(&Mark) -> bool,
    ) -> Result<u64, ImportError> {
        let mut put = self.conn.prepare(
            "INSERT INTO staging.theirs (collection, rkey, cid, known) VALUES (?1, ?2, ?3, ?4)",
        )?;
        let (mut records, mut failure) = (0, None);
        let mut one = |key: &[u8], cid: &Cid| -> Result<(), ImportError> {
            let path = core::str::from_utf8(key).ok();
            let path = path
                .and_then(|path| RepoPath::new(path).ok())
                .ok_or_else(|| {
                    ImportError::InvalidPath(String::from_utf8_lossy(key).into_owned())
                })?;
            let (collection, rkey, cid) = (path.collection(), path.rkey(), cid.as_bytes());
            room = room
                .checked_sub(key.len() as u64)
                .ok_or(ImportError::TooMuchRepetition)?;
            let known = known(&mark(collection, rkey, cid));
            put.execute((collection, rkey, cid, known))?;
            records += 1;
            Ok(())
        };
        // Each block was checked against its hash when it was parked.
        let options = WalkOptions {
            check_hashes: false,
        };
        let walked = walk(
            &mut Parked::new(&self.conn)?,
            root,
            options,
            |visit| match visit {
                Visit::Node { .. } => true,
                Visit::Leaf { key, value } => {
                    failure = one(key, value).err();
                    failure.is_none()
                }
            },
        );
        match (failure, walked) {
            (Some(e), _) => Err(e),
            (None, Ok(())) => Ok(records),
            (None, Err(TreeError::Store(e))) => Err(e.into()),
            (None, Err(e)) => Err(ImportError::Tree(e.to_string())),
        }
    }
}

/// A record of which the collection and the record key are the first in this row, and what
/// it is there and here in these columns.
fn difference(row: &Row<'_>, there: usize, here: usize) -> Result<Difference, Error> {
    let cid = |at: usize| -> Result<Option<Cid>, Error> {
        let bytes: Option<Vec<u8>> = row.get(at)?;
        bytes.as_deref().map(cid_column).transpose()
    };
    Ok(Difference {
        there: cid(there)?,
        here: cid(here)?,
        collection: row.get(0)?,
        rkey: row.get(1)?,
    })
}

impl Compared<'_> {
    /// How many records differ like this, but for those that were brought.
    pub fn count(&self, how: Differs) -> Result<u64, Error> {
        let count: i64 = self
            .staging
            .conn
            .prepare_cached("SELECT count(*) FROM staging.differs WHERE how = ?1")?
            .query_row([how as i64], |row| row.get(0))?;
        Ok(count.unsigned_abs())
    }

    /// Notes that one of them is here by now as it is there.
    pub fn brought(&self, how: Differs, one: &Difference) -> Result<(), Error> {
        let conn = self.staging.conn;
        let name = (&one.collection, &one.rkey);
        conn.prepare_cached(
            "UPDATE staging.theirs SET known = 1 WHERE collection = ?1 AND rkey = ?2",
        )?
        .execute(name)?;
        conn.prepare_cached(
            "DELETE FROM staging.differs WHERE collection = ?1 AND rkey = ?2 AND how = ?3",
        )?
        .execute((name.0, name.1, how as i64))?;
        Ok(())
    }

    /// Keeps what is known by now of what that server has, for the next time: what is
    /// here as it is there, or was here and has been changed or deleted since. If that is
    /// all of it, it is known as well where the repo stands there. What was deleted there
    /// and is still here stays known to have been there.
    pub fn settle(&self) -> Result<(), Error> {
        if self.server.is_empty() {
            return Ok(());
        }
        let conn = self.staging.conn;
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        let mut had = Vec::new();
        for sql in [
            "SELECT collection, rkey, cid FROM staging.theirs WHERE known",
            "SELECT collection, rkey, here FROM staging.differs WHERE how IN (2, 3)",
        ] {
            let mut stmt = tx.prepare(sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                had.push(mark_in(row)?);
            }
        }
        // Of what is not the same at both, what is here may have been there before.
        let before = marks(&tx, "had", self.account, &self.server)?;
        let mut stmt =
            tx.prepare("SELECT collection, rkey, here FROM staging.differs WHERE how = 5")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            had.extend(Some(mark_in(row)?).filter(|it| before.binary_search(it).is_ok()));
        }
        drop(rows);
        drop(stmt);
        had.sort_unstable();
        // What is only here changes nothing in what is known of what is there.
        let is_left = tx
            .prepare("SELECT 1 FROM staging.differs WHERE how <> 6")?
            .exists([])?;
        let now = (!is_left).then_some(self.now);
        keep_had(&tx, self.account, &self.server, now, &had)?;
        tx.commit()?;
        Ok(())
    }

    /// How many records here would be lost if what is there took their place: they are not
    /// there as they are here, and are not known to have been at any other server. What was
    /// sent to one, and was not seen there since, is not known to have arrived. With the
    /// first of them, at most `limit`. None, if nothing is known of any other server: then
    /// it cannot be told of any.
    pub fn only_ever_here(&self, limit: usize) -> Result<(u64, Vec<Difference>), Error> {
        let conn = self.staging.conn;
        let (mut count, mut some) = (0, Vec::new());
        if !present(conn)? {
            return Ok((count, some));
        }
        let mut known: Vec<Mark> = Vec::new();
        let mut is_any = false;
        // What was sent to a server is not known to have arrived there. What was taken in
        // here did come from one.
        let mut stmt = conn.prepare(
            "SELECT had, iif(server = ?2, sent, NULL) FROM elsewhere
             WHERE account = ?1 AND (had IS NOT NULL OR sent IS NOT NULL)",
        )?;
        let mut rows = stmt.query((self.account, ANY))?;
        while let Some(row) = rows.next()? {
            is_any = true;
            for at in [0, 1] {
                let marks = row.get_ref(at)?.as_blob_or_null();
                let marks = marks.map_err(rusqlite::Error::from)?.unwrap_or_default();
                known.extend(marks.as_chunks().0);
            }
        }
        known.sort_unstable();
        if !is_any {
            return Ok((count, some));
        }
        let mut stmt = conn.prepare(
            "SELECT r.collection, r.rkey, r.cid, t.cid
             FROM main.record r LEFT JOIN staging.theirs t USING (collection, rkey)
             WHERE r.account = ?1 AND r.cid IS NOT t.cid ORDER BY 1, 2",
        )?;
        let mut rows = stmt.query([self.account])?;
        while let Some(row) = rows.next()? {
            if known.binary_search(&mark_in(row)?).is_ok() {
                continue;
            }
            count += 1;
            if some.len() < limit {
                some.push(difference(row, 3, 2)?);
            }
        }
        Ok((count, some))
    }

    /// How many records here have none under their name there, whatever is known of why, with
    /// the first of them, at most `limit`.
    pub fn not_there(&self, limit: usize) -> Result<(u64, Vec<Difference>), Error> {
        let (mut count, mut some) = (0, Vec::new());
        let mut stmt = self.staging.conn.prepare(NOT_THERE)?;
        let mut rows = stmt.query([self.account])?;
        while let Some(row) = rows.next()? {
            count += 1;
            if some.len() < limit {
                some.push(difference(row, 3, 2)?);
            }
        }
        Ok((count, some))
    }

    /// The records that differ like this, in the order of their names: at most
    /// `limit` of those after one of them.
    pub fn some(
        &self,
        how: Differs,
        after: Option<&Difference>,
        limit: u32,
    ) -> Result<Vec<Difference>, Error> {
        let after = after.map_or(("", ""), |it| (&it.collection, &it.rkey));
        let mut stmt = self.staging.conn.prepare_cached(
            "SELECT collection, rkey, there, here FROM staging.differs
             WHERE how = ?1 AND (collection, rkey) > (?2, ?3)
             ORDER BY collection, rkey LIMIT ?4",
        )?;
        let mut rows = stmt.query((how as i64, after.0, after.1, limit))?;
        let mut some = Vec::new();
        while let Some(row) = rows.next()? {
            some.push(difference(row, 2, 3)?);
        }
        Ok(some)
    }

    /// The bytes of a record that is there, if the server gave them.
    pub fn record(&self, cid: &Cid) -> Result<Option<Vec<u8>>, Error> {
        let mut bytes = Vec::new();
        let found = Parked::new(self.staging.conn)?.get(cid, &mut bytes)?;
        Ok(found.then_some(bytes))
    }
}
