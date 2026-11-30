//! Where repos live on disk: one SQLite file.
//!
//! The layout follows the build plan. Records are stored whole, keyed by
//! account, collection and record key, so reading or listing them never
//! touches the tree. Tree nodes are stored by CID. A full export is two table
//! scans.
//!
//! Everything that handles a whole repo, import and export, works a block at
//! a time, so its memory use does not depend on the size of the repo.

mod error;
mod export;
mod import;
mod schema;

pub use error::{Error, ImportError};
pub use export::ExportReport;
pub use import::{ImportOptions, ImportReport, MAX_BLOCK_LEN};

use rusqlite::{Connection, OptionalExtension};
use solarpds_drisl::Cid;
use solarpds_mst::BlockStore;
use solarpds_syntax::Tid;
use std::path::{Path, PathBuf};

/// One account's repo, as the store knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// The store's own small number for the account.
    pub id: i64,
    /// The account's DID.
    pub did: String,
    /// The CID of the current commit.
    pub commit: Cid,
    /// The current revision.
    pub rev: Tid,
    /// The root of the repo's tree.
    pub data: Cid,
}

/// A record and the CID that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// The record's CID.
    pub cid: Cid,
    /// The record's bytes, in DRISL.
    pub bytes: Vec<u8>,
}

/// An open store.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
    path: PathBuf,
}

/// Reads a CID out of a column.
fn cid_column(bytes: &[u8]) -> Result<Cid, Error> {
    Cid::from_bytes(bytes).map_err(|_| Error::Corrupt("a stored CID is malformed"))
}

/// Revisions are stored as integers. A TID with its top bit set would come
/// back negative and sort before every other, so those are never stored: see
/// [`ImportError::RevOutOfRange`].
fn rev_column(value: i64) -> Result<Tid, Error> {
    let micros =
        u64::try_from(value).map_err(|_| Error::Corrupt("a stored revision is negative"))?;
    // The low ten bits are the clock identifier, which always fits.
    Tid::from_parts(micros >> 10, (micros & 0x3ff) as u16)
        .ok_or(Error::Corrupt("a stored revision is out of range"))
}

fn rev_value(rev: Tid) -> Option<i64> {
    // `from_parts` refuses anything a later revision could not follow.
    Tid::from_parts(rev.timestamp_micros(), rev.clock_id())?;
    i64::try_from(rev.as_u64()).ok()
}

impl Store {
    /// Opens the store at `path`, creating it if it is not there.
    ///
    /// Refuses a file that is not a store, and one written by a newer version
    /// of this code.
    pub fn open(path: &Path) -> Result<Store, Error> {
        // An import that was cut short leaves its scratch file behind.
        let _ = std::fs::remove_file(import::staging_path(path));
        let conn = Connection::open(path)?;
        schema::prepare(&conn)?;
        Ok(Store {
            conn,
            path: path.to_path_buf(),
        })
    }

    /// The account with this DID, if the store has it.
    pub fn account(&self, did: &str) -> Result<Option<Account>, Error> {
        let row = self
            .conn
            .prepare_cached("SELECT id, commit_cid, rev, data_cid FROM account WHERE did = ?1")?
            .query_row([did], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                ))
            })
            .optional()?;
        let Some((id, commit, rev, data)) = row else {
            return Ok(None);
        };
        Ok(Some(Account {
            id,
            did: did.to_owned(),
            commit: cid_column(&commit)?,
            rev: rev_column(rev)?,
            data: cid_column(&data)?,
        }))
    }

    /// The DID of every account in the store, in order.
    pub fn account_dids(&self) -> Result<Vec<String>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT did FROM account ORDER BY did")?;
        let dids = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(dids)
    }

    /// The signed commit block of an account.
    pub fn commit_bytes(&self, account: &Account) -> Result<Vec<u8>, Error> {
        self.conn
            .prepare_cached("SELECT commit_bytes FROM account WHERE id = ?1")?
            .query_row([account.id], |row| row.get(0))
            .map_err(Error::from)
    }

    /// One record.
    pub fn record(
        &self,
        account: &Account,
        collection: &str,
        rkey: &str,
    ) -> Result<Option<Record>, Error> {
        let row = self
            .conn
            .prepare_cached("SELECT cid, bytes FROM record WHERE account = ?1 AND collection = ?2 AND rkey = ?3")?
            .query_row((account.id, collection, rkey), |row| {
                Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .optional()?;
        match row {
            Some((cid, bytes)) => Ok(Some(Record {
                cid: cid_column(&cid)?,
                bytes,
            })),
            None => Ok(None),
        }
    }

    /// The collections an account has records in, in order.
    pub fn collections(&self, account: &Account) -> Result<Vec<String>, Error> {
        // Hop from each collection to the next through the primary key, so
        // the cost follows the number of collections, not of records.
        let mut stmt = self.conn.prepare_cached(
            "SELECT min(collection) FROM record WHERE account = ?1 AND collection > ?2",
        )?;
        let mut out: Vec<String> = Vec::new();
        loop {
            let after = out.last().map(String::as_str).unwrap_or_default();
            let next: Option<String> = stmt.query_row((account.id, after), |row| row.get(0))?;
            match next {
                Some(collection) => out.push(collection),
                None => return Ok(out),
            }
        }
    }

    /// Lists records in one collection, calling `each` with every record key
    /// and record in turn.
    ///
    /// Keys come in rising order, or falling if `reverse`. `after` skips to
    /// just past a key, which is how a caller pages. At most `limit` records
    /// are visited. Returns how many were.
    pub fn list_records(
        &self,
        account: &Account,
        collection: &str,
        after: Option<&str>,
        reverse: bool,
        limit: usize,
        mut each: impl FnMut(&str, &Cid, &[u8]),
    ) -> Result<usize, Error> {
        let sql = if reverse {
            "SELECT rkey, cid, bytes FROM record
             WHERE account = ?1 AND collection = ?2 AND (?3 IS NULL OR rkey < ?3)
             ORDER BY rkey DESC LIMIT ?4"
        } else {
            "SELECT rkey, cid, bytes FROM record
             WHERE account = ?1 AND collection = ?2 AND (?3 IS NULL OR rkey > ?3)
             ORDER BY rkey ASC LIMIT ?4"
        };
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self.conn.prepare_cached(sql)?;
        let mut rows = stmt.query((account.id, collection, after, limit))?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let rkey = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
            let cid = cid_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?;
            each(
                rkey,
                &cid,
                row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?,
            );
            count += 1;
        }
        Ok(count)
    }

    /// The account's tree nodes, as something the tree code can read from.
    pub fn nodes<'s>(&'s self, account: &Account) -> impl BlockStore<Error = rusqlite::Error> + 's {
        Nodes {
            conn: &self.conn,
            account: account.id,
        }
    }

    /// How many tree nodes and records the store holds, over all accounts.
    pub fn counts(&self) -> Result<(u64, u64), Error> {
        let count = |sql: &str| -> Result<u64, Error> {
            let n: i64 = self.conn.query_row(sql, [], |row| row.get(0))?;
            Ok(u64::try_from(n).unwrap_or(0))
        };
        Ok((
            count("SELECT count(*) FROM node")?,
            count("SELECT count(*) FROM record")?,
        ))
    }
}

/// One account's rows of the node table.
struct Nodes<'c> {
    conn: &'c Connection,
    account: i64,
}

impl BlockStore for Nodes<'_> {
    type Error = rusqlite::Error;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, rusqlite::Error> {
        buf.clear();
        let mut stmt = self
            .conn
            .prepare_cached("SELECT bytes FROM node WHERE account = ?1 AND cid = ?2")?;
        let mut rows = stmt.query((self.account, cid.as_bytes().as_slice()))?;
        match rows.next()? {
            Some(row) => {
                buf.extend_from_slice(row.get_ref(0)?.as_blob()?);
                Ok(true)
            }
            None => Ok(false),
        }
    }
}
