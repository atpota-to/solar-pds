//! Writing to a repo: one commit, in one transaction, with its event.
//!
//! Everything a commit changes goes in together: the new tree nodes in and
//! the replaced ones out, the records, which blobs they refer to, the
//! account's head, and the firehose frame that announces it. Either all of
//! it is on disk or none of it is, so the repo and its event log cannot
//! disagree after a power cut. Waking whoever is waiting for the event is
//! for the caller, after this returns.

use crate::blob::{INSERT_REFERENCE, note_references};
use crate::{Account, Error, Store, account_row, rev_value};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::Cid;
use solarpds_mst::BlockStore;
use solarpds_repo::{
    Commit, CommitEvent, Curve, Event, MAX_EVENT_BLOCK_BYTES, RepoOp, SigningKey, Write,
    WriteError as TreeWriteError, apply_writes, blob_refs, empty_tree, encode_event, record_type,
    write_block, write_header,
};
use solarpds_syntax::{Did, Tid};
use std::fmt;

/// How long events are kept for a reader to catch up from, in
/// microseconds: three days.
const KEEP_EVENTS_MICROS: u64 = 3 * 24 * 60 * 60 * 1_000_000;

/// The most old events one commit clears out. Trimming a little at a time
/// keeps every commit's cost bounded, however long the log was left.
const TRIM_PER_COMMIT: i64 = 64;

/// The clock identifier in the revisions this server makes.
const CLOCK_ID: u16 = 0;

/// One change to a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordWrite<'a> {
    /// A new record, where there is none.
    Create {
        /// The collection.
        collection: &'a str,
        /// The record key.
        rkey: &'a str,
        /// The record, as canonical DRISL.
        record: &'a [u8],
    },
    /// A record in place of the one there.
    Update {
        /// The collection.
        collection: &'a str,
        /// The record key.
        rkey: &'a str,
        /// The record, as canonical DRISL.
        record: &'a [u8],
    },
    /// No record where there is one.
    Delete {
        /// The collection.
        collection: &'a str,
        /// The record key.
        rkey: &'a str,
    },
}

impl RecordWrite<'_> {
    fn place(&self) -> (&str, &str) {
        match *self {
            RecordWrite::Create {
                collection, rkey, ..
            }
            | RecordWrite::Update {
                collection, rkey, ..
            }
            | RecordWrite::Delete { collection, rkey } => (collection, rkey),
        }
    }

    fn record(&self) -> Option<&[u8]> {
        match *self {
            RecordWrite::Create { record, .. } | RecordWrite::Update { record, .. } => Some(record),
            RecordWrite::Delete { .. } => None,
        }
    }
}

/// What a commit did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    /// The number of its event on the firehose.
    pub seq: i64,
    /// The new commit.
    pub commit: Cid,
    /// Its revision.
    pub rev: Tid,
    /// The operations, each with what it replaced.
    pub ops: Vec<RepoOp>,
    /// The CID of each record written, in the order of the writes; `None`
    /// for a delete.
    pub records: Vec<Option<Cid>>,
}

/// Why a commit was refused. Nothing is kept from a refused commit.
#[derive(Debug)]
pub enum WriteError {
    /// The store failed.
    Store(Error),
    /// No account with that DID.
    NoSuchAccount,
    /// An account with that DID is already here.
    AccountExists,
    /// Not a valid DID.
    InvalidDid,
    /// The store does not hold the account's signing key, so it cannot
    /// sign a commit.
    NoSigningKey,
    /// The write at this position: the record is not canonical DRISL, not a
    /// map, or its `$type` is missing or is not its collection.
    InvalidRecord(usize, String),
    /// The write at this position refers to a blob that is not here.
    BlobNotFound(usize, Cid),
    /// The change to the tree was refused: a record already there or not
    /// there, a bad path, a path twice, too many writes.
    Tree(TreeWriteError<rusqlite::Error>),
    /// The commit's event would carry more than the firehose allows.
    TooLarge,
    /// No later revision can be made.
    Clock,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Store(e) => write!(f, "{e}"),
            WriteError::NoSuchAccount => f.write_str("no account with that DID"),
            WriteError::AccountExists => f.write_str("an account with that DID is already here"),
            WriteError::InvalidDid => f.write_str("not a valid DID"),
            WriteError::NoSigningKey => {
                f.write_str("this store does not hold the account's signing key")
            }
            WriteError::InvalidRecord(i, why) => write!(f, "write {i}: {why}"),
            WriteError::BlobNotFound(i, cid) => write!(f, "write {i}: blob {cid} is not here"),
            WriteError::Tree(e) => write!(f, "{e}"),
            WriteError::TooLarge => write!(
                f,
                "the commit's blocks come to more than {MAX_EVENT_BLOCK_BYTES} bytes"
            ),
            WriteError::Clock => f.write_str("no later revision can be made"),
        }
    }
}

impl std::error::Error for WriteError {}

impl<E: Into<Error>> From<E> for WriteError {
    fn from(e: E) -> Self {
        WriteError::Store(e.into())
    }
}

/// Keys are kept as one byte naming the curve and the 32 secret bytes.
fn key_bytes(key: &SigningKey) -> Vec<u8> {
    let mut out = vec![match key.curve() {
        Curve::K256 => 1,
        Curve::P256 => 2,
    }];
    out.extend_from_slice(&key.to_bytes());
    out
}

fn key_from_bytes(bytes: &[u8]) -> Result<SigningKey, Error> {
    let corrupt = || Error::Corrupt("a stored signing key is malformed");
    let (curve, secret) = bytes.split_first().ok_or_else(corrupt)?;
    let curve = match curve {
        1 => Curve::K256,
        2 => Curve::P256,
        _ => return Err(corrupt()),
    };
    SigningKey::from_bytes(curve, secret).map_err(|_| corrupt())
}

/// Appends an event and returns its number. The number is part of the
/// frame, so the row goes in first to learn it.
fn append_event(
    tx: &Transaction<'_>,
    account: i64,
    micros: u64,
    event: &Event<'_>,
) -> Result<i64, Error> {
    let time = i64::try_from(micros).map_err(|_| Error::Corrupt("a time out of range"))?;
    tx.prepare_cached("INSERT INTO event (account, time, frame) VALUES (?1, ?2, x'')")?
        .execute((account, time))?;
    let seq = tx.last_insert_rowid();
    let mut frame = Vec::new();
    encode_event(seq, micros, event, &mut frame);
    tx.prepare_cached("UPDATE event SET frame = ?2 WHERE seq = ?1")?
        .execute((seq, frame))?;
    Ok(seq)
}

/// Removes a few of the oldest events, if they are older than the log
/// keeps.
fn trim_events(tx: &Transaction<'_>, micros: u64) -> Result<(), Error> {
    let cutoff = i64::try_from(micros.saturating_sub(KEEP_EVENTS_MICROS)).unwrap_or(i64::MAX);
    tx.prepare_cached(
        "DELETE FROM event WHERE seq IN
           (SELECT seq FROM event WHERE time < ?1 ORDER BY seq LIMIT ?2)",
    )?
    .execute((cutoff, TRIM_PER_COMMIT))?;
    Ok(())
}

impl Store {
    /// Keeps the account's signing key, so that the store can sign its
    /// commits. The key is the account itself: whoever has the store file
    /// can sign as the account.
    pub fn set_signing_key(&self, did: &str, key: &SigningKey) -> Result<(), Error> {
        let changed = self.conn.execute(
            "UPDATE account SET signing_key = ?2 WHERE did = ?1",
            (did, key_bytes(key)),
        )?;
        if changed == 0 {
            return Err(Error::NoSuchAccount);
        }
        Ok(())
    }

    /// Makes a new account with an empty repo, signed with `key`, which the
    /// store keeps. Its events say who it is, that it is active, and its
    /// first commit.
    pub fn create_account(
        &self,
        did: &str,
        key: &SigningKey,
        now_micros: u64,
    ) -> Result<Committed, WriteError> {
        if Did::new(did).is_err() {
            return Err(WriteError::InvalidDid);
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM account WHERE did = ?1)",
            [did],
            |row| row.get(0),
        )?;
        if exists {
            return Err(WriteError::AccountExists);
        }
        let (root, root_bytes) = empty_tree();
        let rev = Tid::next(None, now_micros, CLOCK_ID).ok_or(WriteError::Clock)?;
        let rev_number = rev_value(rev).ok_or(WriteError::Clock)?;
        let commit = Commit::sign(did, rev, root, None, key);
        let mut commit_bytes = Vec::new();
        commit.encode(&mut commit_bytes);
        let commit_cid = Cid::of_drisl(&commit_bytes);
        tx.execute(
            "INSERT INTO account (did, commit_cid, commit_bytes, rev, data_cid, signing_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (
                did,
                commit_cid.as_bytes().as_slice(),
                &commit_bytes,
                rev_number,
                root.as_bytes().as_slice(),
                key_bytes(key),
            ),
        )?;
        let account = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO node (account, cid, bytes, rev) VALUES (?1, ?2, ?3, ?4)",
            (account, root.as_bytes().as_slice(), &root_bytes, rev_number),
        )?;
        let mut car = Vec::new();
        write_header(&mut car, &commit_cid);
        write_block(&mut car, &commit_cid, &commit_bytes);
        write_block(&mut car, &root, &root_bytes);
        append_event(
            &tx,
            account,
            now_micros,
            &Event::Identity { did, handle: None },
        )?;
        append_event(
            &tx,
            account,
            now_micros,
            &Event::Account {
                did,
                active: true,
                status: None,
            },
        )?;
        let seq = append_event(
            &tx,
            account,
            now_micros,
            &Event::Commit(CommitEvent {
                repo: did,
                commit: commit_cid,
                rev,
                since: None,
                blocks: &car,
                ops: &[],
                prev_data: None,
            }),
        )?;
        tx.commit()?;
        Ok(Committed {
            seq,
            commit: commit_cid,
            rev,
            ops: Vec::new(),
            records: Vec::new(),
        })
    }

    /// Commits a batch of record writes to the account's repo, signed with
    /// the key the store holds for it, at `now_micros` or just after the
    /// last revision if the clock is behind.
    ///
    /// Each record must be canonical DRISL, a map, with a `$type` that is
    /// its collection, and every blob it refers to must be here. The tree
    /// change is checked by running it backwards, as a relay does, before
    /// anything is kept.
    pub fn write(
        &self,
        did: &str,
        writes: &[RecordWrite<'_>],
        now_micros: u64,
    ) -> Result<Committed, WriteError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut stmt = tx.prepare_cached(
            "SELECT id, did, commit_cid, rev, data_cid, handle, signing_key FROM account
             WHERE did = ?1",
        )?;
        let found: Option<(Account, Option<Vec<u8>>)> = {
            let mut rows = stmt.query([did])?;
            match rows.next()? {
                Some(row) => Some((account_row(row)?, row.get(6)?)),
                None => None,
            }
        };
        drop(stmt);
        let (account, key) = found.ok_or(WriteError::NoSuchAccount)?;
        let key = key_from_bytes(&key.ok_or(WriteError::NoSigningKey)?)?;

        // The records, each checked, and the paths and CIDs the tree needs.
        let paths: Vec<String> = writes
            .iter()
            .map(|w| {
                let (collection, rkey) = w.place();
                format!("{collection}/{rkey}")
            })
            .collect();
        let mut records = Vec::with_capacity(writes.len());
        for (i, write) in writes.iter().enumerate() {
            let Some(record) = write.record() else {
                records.push(None);
                continue;
            };
            let (collection, _) = write.place();
            match record_type(record) {
                Ok(Some(kind)) if kind == collection => {}
                Ok(Some(kind)) => {
                    return Err(WriteError::InvalidRecord(
                        i,
                        format!("its $type is {kind}, not its collection, {collection}"),
                    ));
                }
                Ok(None) => {
                    return Err(WriteError::InvalidRecord(i, "it has no $type".into()));
                }
                Err(e) => return Err(WriteError::InvalidRecord(i, e.to_string())),
            }
            for found in blob_refs(record).unwrap_or_default() {
                if !self.blob_is_held(&account, &found.cid)? {
                    return Err(WriteError::BlobNotFound(i, found.cid));
                }
            }
            records.push(Some(Cid::of_drisl(record)));
        }
        let tree_writes: Vec<Write<'_>> = writes
            .iter()
            .zip(&paths)
            .zip(&records)
            .map(|((write, path), cid)| match (write, cid) {
                (RecordWrite::Create { .. }, Some(cid)) => Write::Create { path, cid: *cid },
                (RecordWrite::Update { .. }, Some(cid)) => Write::Update { path, cid: *cid },
                _ => Write::Delete { path },
            })
            .collect();

        let change = apply_writes(&mut self.nodes(&account), Some(&account.data), &tree_writes)
            .map_err(WriteError::Tree)?;
        let rev = Tid::next(Some(account.rev), now_micros, CLOCK_ID).ok_or(WriteError::Clock)?;
        let rev_number = rev_value(rev).ok_or(WriteError::Clock)?;
        let commit = Commit::sign(did, rev, change.root, None, &key);
        let mut commit_bytes = Vec::new();
        commit.encode(&mut commit_bytes);
        let commit_cid = Cid::of_drisl(&commit_bytes);

        // What the event carries: the commit, the new nodes, the unchanged
        // nodes that prove the change, and the new records.
        let mut car = Vec::new();
        write_header(&mut car, &commit_cid);
        write_block(&mut car, &commit_cid, &commit_bytes);
        for (cid, bytes) in &change.added {
            write_block(&mut car, cid, bytes);
        }
        let mut nodes = self.nodes(&account);
        let mut scratch = Vec::new();
        for cid in &change.proof {
            if !nodes.get(cid, &mut scratch)? {
                return Err(Error::Corrupt("a tree node the change needs is missing").into());
            }
            write_block(&mut car, cid, &scratch);
        }
        for (write, cid) in writes.iter().zip(&records) {
            if let (Some(record), Some(cid)) = (write.record(), cid) {
                write_block(&mut car, cid, record);
            }
        }
        if car.len() > MAX_EVENT_BLOCK_BYTES {
            return Err(WriteError::TooLarge);
        }

        // The tree.
        for cid in &change.removed {
            tx.prepare_cached("DELETE FROM node WHERE account = ?1 AND cid = ?2")?
                .execute((account.id, cid.as_bytes().as_slice()))?;
        }
        for (cid, bytes) in &change.added {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO node (account, cid, bytes, rev) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute((account.id, cid.as_bytes().as_slice(), bytes, rev_number))?;
        }
        // The records, and which blobs they refer to.
        let mut put_reference = tx.prepare_cached(INSERT_REFERENCE)?;
        for (write, cid) in writes.iter().zip(&records) {
            let (collection, rkey) = write.place();
            tx.prepare_cached(
                "DELETE FROM record_blob WHERE account = ?1 AND collection = ?2 AND rkey = ?3",
            )?
            .execute((account.id, collection, rkey))?;
            match (write.record(), cid) {
                (Some(record), Some(cid)) => {
                    tx.prepare_cached(
                        "INSERT OR REPLACE INTO record (account, collection, rkey, cid, bytes, rev)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    )?
                    .execute((
                        account.id,
                        collection,
                        rkey,
                        cid.as_bytes().as_slice(),
                        record,
                        rev_number,
                    ))?;
                    note_references(&mut put_reference, account.id, collection, rkey, record)?;
                }
                _ => {
                    tx.prepare_cached(
                        "DELETE FROM record WHERE account = ?1 AND collection = ?2 AND rkey = ?3",
                    )?
                    .execute((account.id, collection, rkey))?;
                }
            }
        }
        drop(put_reference);
        // The head.
        tx.prepare_cached(
            "UPDATE account SET commit_cid = ?2, commit_bytes = ?3, rev = ?4, data_cid = ?5
             WHERE id = ?1",
        )?
        .execute((
            account.id,
            commit_cid.as_bytes().as_slice(),
            &commit_bytes,
            rev_number,
            change.root.as_bytes().as_slice(),
        ))?;
        // The event.
        let seq = append_event(
            &tx,
            account.id,
            now_micros,
            &Event::Commit(CommitEvent {
                repo: did,
                commit: commit_cid,
                rev,
                since: Some(account.rev),
                blocks: &car,
                ops: &change.ops,
                prev_data: Some(change.prev_root),
            }),
        )?;
        trim_events(&tx, now_micros)?;
        tx.commit()?;
        Ok(Committed {
            seq,
            commit: commit_cid,
            rev,
            ops: change.ops,
            records,
        })
    }

    /// Whether the blob is here at all, whether or not a record refers to
    /// it yet: a record being written may be the first.
    fn blob_is_held(&self, account: &Account, cid: &Cid) -> Result<bool, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT 1 FROM blob WHERE account = ?1 AND cid = ?2")?
            .query_row((account.id, cid.as_bytes().as_slice()), |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Up to `limit` events after `after`, oldest first: their numbers and
    /// frames.
    pub fn events_after(&self, after: i64, limit: usize) -> Result<Vec<(i64, Vec<u8>)>, Error> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self
            .conn
            .prepare_cached("SELECT seq, frame FROM event WHERE seq > ?1 ORDER BY seq LIMIT ?2")?;
        let rows = stmt.query_map((after, limit), |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The events after `after`, oldest first, up to 64 of them and about
    /// `max_bytes` of frames: at least one if there is one, however large.
    pub fn next_events(&self, after: i64, max_bytes: usize) -> Result<Vec<(i64, Vec<u8>)>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT seq, frame FROM event WHERE seq > ?1 ORDER BY seq LIMIT 64")?;
        let mut rows = stmt.query([after])?;
        let mut out = Vec::new();
        let mut bytes = 0usize;
        while let Some(row) = rows.next()? {
            if !out.is_empty() && bytes >= max_bytes {
                break;
            }
            let frame: Vec<u8> = row.get(1)?;
            bytes += frame.len();
            out.push((row.get(0)?, frame));
        }
        Ok(out)
    }

    /// The numbers of the oldest and newest events kept, if there are any.
    pub fn event_range(&self) -> Result<Option<(i64, i64)>, Error> {
        let (low, high): (Option<i64>, Option<i64>) =
            self.conn
                .query_row("SELECT min(seq), max(seq) FROM event", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?;
        Ok(low.zip(high))
    }
}
