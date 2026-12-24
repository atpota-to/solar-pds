//! Writing to a repo: one commit, in one transaction, with its event.
//!
//! Everything a commit changes goes in together: the new tree nodes in and
//! the replaced ones out, the records, which blobs they refer to, the
//! account's head, and the firehose frame that announces it. Either all of
//! it is on disk or none of it is, so the repo and its event log cannot
//! disagree after a power cut. After the commit, a server running on the
//! same store is told there is something new.

use crate::blob::{INSERT_REFERENCE, note_references};
use crate::{Account, Error, Store, account_row, rev_column, rev_value};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::{Cid, Value};
use solarpds_mst::BlockStore;
use solarpds_repo::{
    Commit, CommitEvent, Curve, Event, MAX_EVENT_BLOCK_BYTES, PublicKey, RepoOp, SigningKey, Write,
    WriteError as TreeWriteError, apply_writes, atproto_key, blob_refs, empty_tree, encode_event,
    record_type, write_block, write_header,
};
use solarpds_syntax::{Did, Tid};
use std::collections::HashSet;
use std::fmt;

/// How long events are kept for a reader to catch up from, in
/// microseconds: three days.
const KEEP_EVENTS_MICROS: u64 = 3 * 24 * 60 * 60 * 1_000_000;

/// The most old events one commit clears out. Trimming a little at a time
/// keeps every commit's cost bounded, however long the log was left.
const TRIM_PER_COMMIT: i64 = 64;

/// The most events the log keeps, whatever their times say. Three days of
/// even a busy account is a few thousand; this bounds the log, at about
/// 4 KB an event, when a clock that was wrong keeps events from looking
/// old.
pub const MAX_EVENTS_KEPT: i64 = 20_000;

/// How many events past the start of a run stamped far ahead trimming looks
/// for its end. Each is a few kilobytes read inside the commit.
const RUN_LOOK: i64 = 1024;

/// How far ahead of the clock the newest event's time may be and still be
/// carried forward to the next event, in microseconds: five minutes.
const CARRY_MICROS: u64 = 5 * 60 * 1_000_000;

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
    /// The number of its event on the firehose. `None` when nothing
    /// changed, so that no commit was made: every write was an update to
    /// the record already there.
    pub seq: Option<i64>,
    /// The new commit, or the current one if nothing changed.
    pub commit: Cid,
    /// Its revision.
    pub rev: Tid,
    /// The operations, each with what it replaced. An update to the record
    /// already there has none.
    pub ops: Vec<RepoOp>,
    /// The CID of each record written, in the order of the writes; `None`
    /// for a delete.
    pub records: Vec<Option<Cid>>,
}

/// What a commit is made on condition of, checked inside its transaction:
/// that nothing has changed since the client last looked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Expect {
    /// The account's current commit must be this one.
    pub commit: Option<Cid>,
    /// For a write, by its position, the record that must be at its place
    /// now: `Some(None)` for none. Positions not given are not checked.
    pub records: Vec<(usize, Option<Cid>)>,
}

/// What a record says of a blob that is not as the blob was taken in. The two
/// are apart because a client is told which of them it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobDifference {
    /// Its MIME type.
    Type {
        /// The one in the record.
        given: String,
        /// The one it was taken in as.
        held: String,
    },
    /// Its size in bytes.
    Size {
        /// The one in the record.
        given: i64,
        /// The one it has.
        held: i64,
    },
}

impl fmt::Display for BlobDifference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlobDifference::Type { given, held } => {
                write!(f, "the record says {given}, and it was taken in as {held}")
            }
            BlobDifference::Size { given, held } => {
                write!(f, "the record says {given} bytes, and it is {held}")
            }
        }
    }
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
    /// The write at this position gives a blob that is here a different
    /// MIME type or size from the one it was taken in with.
    BlobDiffers(usize, Cid, BlobDifference),
    /// The account's DID document names a different `#atproto` key from
    /// the one the store would sign with, so every relay would refuse the
    /// commit.
    KeyNotInDocument,
    /// The change to the tree was refused: a record already there or not
    /// there, a bad path, a path twice, too many writes.
    Tree(TreeWriteError<rusqlite::Error>),
    /// The commit's event would carry more than the firehose allows.
    TooLarge,
    /// No later revision can be made.
    Clock,
    /// The repo, or a record in it, is not what [`Expect`] says it must be.
    Swap(String),
    /// The account is not active here: being moved in, or moved away.
    Deactivated,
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
            WriteError::BlobDiffers(i, cid, why) => write!(f, "write {i}: blob {cid}: {why}"),
            WriteError::KeyNotInDocument => f.write_str(
                "the account's DID document names a different #atproto key from the one this \
                 store signs with, so relays would refuse the commit",
            ),
            WriteError::Tree(e) => write!(f, "{e}"),
            WriteError::TooLarge => write!(
                f,
                "the commit's blocks come to more than {MAX_EVENT_BLOCK_BYTES} bytes"
            ),
            WriteError::Clock => f.write_str("no later revision can be made"),
            WriteError::Swap(what) => f.write_str(what),
            WriteError::Deactivated => f.write_str("the account is deactivated"),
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

/// A commit of this repo at this revision, signed with this key: its CID and its
/// bytes.
fn signed(did: &str, rev: Tid, root: Cid, key: &SigningKey) -> (Cid, Vec<u8>) {
    let mut bytes = Vec::new();
    Commit::sign(did, rev, root, None, key).encode(&mut bytes);
    (Cid::of_drisl(&bytes), bytes)
}

/// Signs what an account's repo holds once more, as its next revision, if the
/// commit it stands at is not signed with the account's key here. So it is after
/// a move, until the account writes something: the commit is as it came, and
/// whoever goes by the DID document from now on finds only this store's key
/// there, and cannot check it. Nothing is done if there is no key here, or the
/// document names another, or no revision can follow.
pub(crate) fn sign_head(tx: &Transaction<'_>, id: i64, now_micros: u64) -> Result<(), Error> {
    type Row = (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>);
    let (commit, key, doc): Row = tx
        .prepare_cached("SELECT commit_bytes, signing_key, did_doc FROM account WHERE id = ?1")?
        .query_row([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    let Some(key) = key.as_deref().map(key_from_bytes).transpose()? else {
        return Ok(());
    };
    let is_named = doc.is_none_or(|doc| {
        Value::decode(&doc).is_ok_and(|doc| atproto_key(&doc) == Some(key.public()))
    });
    let commit =
        Commit::decode(&commit).map_err(|_| Error::Corrupt("a stored commit is malformed"))?;
    if !is_named || commit.verify(&key.public()).is_ok() {
        return Ok(());
    }
    let next = Tid::next(Some(commit.rev), now_micros, CLOCK_ID);
    let Some((rev, number)) = next.and_then(|rev| Some((rev, rev_value(rev)?))) else {
        return Ok(());
    };
    let (cid, bytes) = signed(&commit.did, rev, commit.data, &key);
    tx.prepare_cached(
        "UPDATE account SET commit_cid = ?2, commit_bytes = ?3, rev = ?4 WHERE id = ?1",
    )?
    .execute((id, cid.as_bytes().as_slice(), &bytes, number))?;
    Ok(())
}

/// Appends an event and returns its number. The number is part of the
/// frame, so the row goes in first to learn it.
///
/// Its time is the clock's, or the newest event's if that is a little later,
/// up to [`CARRY_MICROS`], so that a clock set back a little does not put
/// events out of order. Beyond that the clock's time is taken as it is: a
/// time carried forward from a clock that was once far ahead would stamp
/// every later event with it.
pub(crate) fn append_event(
    tx: &Transaction<'_>,
    account: i64,
    now_micros: u64,
    event: &Event<'_>,
) -> Result<i64, Error> {
    let newest: Option<i64> = tx
        .prepare_cached("SELECT time FROM event ORDER BY seq DESC LIMIT 1")?
        .query_row([], |row| row.get(0))
        .optional()?;
    let micros = match newest.and_then(|t| u64::try_from(t).ok()) {
        Some(newest) if newest > now_micros && newest - now_micros <= CARRY_MICROS => newest,
        _ => now_micros,
    };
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
/// keeps. Only from the front: it stops at the first event young enough to
/// keep, so the log never has a gap that a reader's cursor could fall into,
/// even in a store whose events were stamped out of order. A reader that
/// trimming overtakes is told so (`OutdatedCursor`).
///
/// Which clock was wrong, the one that stamped an event or the one reading
/// it now, cannot be told from the stamps alone. A run of events stamped
/// further ahead of now than the log keeps events for is either real
/// events seen by a clock that is behind now, or events from a clock that
/// was once ahead. Either way, events are in the order they happened: if
/// the first event after the run is older than the log keeps by the
/// clock's own reckoning, the run is older still, and goes. If the clock
/// was once ahead, that is three days after it was put right; if the clock
/// is behind now, it is after the clock has run three days on its own,
/// when the run really is that old. Whatever the stamps, the log holds at
/// most [`MAX_EVENTS_KEPT`].
fn trim_events(tx: &Transaction<'_>, micros: u64) -> Result<(), Error> {
    let cutoff = i64::try_from(micros.saturating_sub(KEEP_EVENTS_MICROS)).unwrap_or(i64::MAX);
    let ahead = i64::try_from(micros.saturating_add(KEEP_EVENTS_MICROS)).unwrap_or(i64::MAX);
    let front: Vec<(i64, i64)> = tx
        .prepare_cached("SELECT seq, time FROM event ORDER BY seq LIMIT ?1")?
        .query_map([TRIM_PER_COMMIT], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let Some(&(first, _)) = front.first() else {
        return Ok(());
    };
    // At most this many from the front, each commit.
    let limit = first + TRIM_PER_COMMIT - 1;
    let mut last_old = None;
    let mut at = first;
    while at <= limit {
        let Some(&(seq, time)) = front.iter().find(|(seq, _)| *seq >= at) else {
            break;
        };
        if time < cutoff {
            last_old = Some(seq);
            at = seq + 1;
            continue;
        }
        if time <= ahead {
            break;
        }
        // A run far ahead: the first event after it, within a bounded
        // look, so that a commit's cost stays bounded too. A longer run is
        // left to the count of events kept.
        let after: Option<(i64, i64)> = tx
            .prepare_cached(
                "SELECT seq, time FROM event WHERE seq > ?1 AND seq <= ?1 + ?3 AND time <= ?2
                 ORDER BY seq LIMIT 1",
            )?
            .query_row((seq, ahead, RUN_LOOK), |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        match after {
            Some((after, time)) if time < cutoff => {
                last_old = Some((after - 1).min(limit));
                at = after;
            }
            _ => break,
        }
    }
    // Event numbers have no gaps, so the count is the span.
    let newest: i64 = tx
        .prepare_cached("SELECT max(seq) FROM event")?
        .query_row([], |row| row.get(0))?;
    let over = newest - first + 1 - MAX_EVENTS_KEPT;
    if over > 0 {
        let last = first + over.min(TRIM_PER_COMMIT) - 1;
        last_old = Some(last_old.map_or(last, |old: i64| old.max(last)));
    }
    if let Some(last) = last_old {
        tx.prepare_cached("DELETE FROM event WHERE seq <= ?1")?
            .execute([last])?;
    }
    Ok(())
}

impl Store {
    /// A service token for the account, signed with the key the store holds
    /// for it, which never leaves the store. `None` if it holds none.
    pub fn sign_service_token(
        &self,
        account: &Account,
        claims_json: &[u8],
    ) -> Result<Option<String>, Error> {
        Ok(self
            .held_key(account)?
            .map(|key| solarpds_repo::token::sign_service(claims_json, &key)))
    }

    /// The key the store signs with for the account, if it holds one.
    pub(crate) fn held_key(&self, account: &Account) -> Result<Option<SigningKey>, Error> {
        let key: Option<Vec<u8>> = self
            .conn
            .prepare_cached("SELECT signing_key FROM account WHERE id = ?1")?
            .query_row([account.id], |row| row.get(0))
            .optional()?
            .flatten();
        key.as_deref().map(key_from_bytes).transpose()
    }

    /// The key the account's service tokens are checked against: the
    /// `#atproto` key of its DID document, as a service finds it, or, with no
    /// document stored, the public half of the key the store signs with.
    /// `None` if there is neither, or the document names no usable key.
    pub fn service_token_key(&self, account: &Account) -> Result<Option<PublicKey>, Error> {
        if let Some(doc) = self.did_doc(account)? {
            let doc = Value::decode(&doc)
                .map_err(|_| Error::Corrupt("a stored DID document is malformed"))?;
            return Ok(atproto_key(&doc));
        }
        self.signing_key_public(account)
    }

    /// The revision at which an account's repo came to hold what it holds. That
    /// of its commit is a later one if it was only signed anew since, when the
    /// account was activated here.
    pub fn repo_written_at(&self, account: &Account) -> Result<Tid, Error> {
        let rev: Option<i64> = self
            .conn
            .prepare_cached("SELECT rev FROM node WHERE account = ?1 AND cid = ?2")?
            .query_row((account.id, account.data.as_bytes().as_slice()), |row| {
                row.get(0)
            })
            .optional()?;
        rev.map_or(Ok(account.rev), rev_column)
    }

    /// The public half of the key the store signs the account's commits
    /// with, if it holds one.
    pub fn signing_key_public(&self, account: &Account) -> Result<Option<PublicKey>, Error> {
        let key: Option<Vec<u8>> = self
            .conn
            .prepare_cached("SELECT signing_key FROM account WHERE id = ?1")?
            .query_row([account.id], |row| row.get(0))
            .optional()?
            .flatten();
        key.map(|key| key_from_bytes(&key).map(|key| key.public()))
            .transpose()
    }

    /// Keeps the account's signing key, so that the store can sign its
    /// commits. The key is the account itself: whoever has the store file
    /// can sign as the account.
    ///
    /// Refused if the store's files can be read by other users.
    pub fn set_signing_key(&self, did: &str, key: &SigningKey) -> Result<(), Error> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        let changed = tx.execute(
            "UPDATE account SET signing_key = ?2 WHERE did = ?1",
            (did, key_bytes(key)),
        )?;
        if changed == 0 {
            return Err(Error::NoSuchAccount);
        }
        tx.commit()?;
        Ok(())
    }

    /// Makes a new account with an empty repo, signed with `key`, which the
    /// store keeps. Its events say who it is, that it is active, and its
    /// first commit.
    ///
    /// Refused if the store's files can be read by other users.
    pub fn create_account(
        &self,
        did: &str,
        key: &SigningKey,
        now_micros: u64,
    ) -> Result<Committed, WriteError> {
        self.create_account_as(did, key, None, now_micros, true)
    }

    /// The same for an account that has from the start the key its repos in
    /// spaces are read with, `kem`. Its spaces are on once its DID document
    /// names that key: see [`Store::spaces_on`].
    pub fn create_account_with_kem(
        &self,
        did: &str,
        key: &SigningKey,
        kem: &[u8; 32],
        now_micros: u64,
    ) -> Result<Committed, WriteError> {
        self.create_account_as(did, key, Some(kem), now_micros, true)
    }

    /// Makes the account for a DID just published that names this server,
    /// `key` and `kem`, the key its repos in spaces are read with, and keeps
    /// its handle and DID document, whatever the power state: the keys are
    /// held nowhere else, and an operation in the PLC directory cannot be
    /// taken back. The one change the store takes while writes are closed;
    /// like every commit, it is synced, so the store is whole if the power
    /// goes after it.
    pub fn keep_published_account(
        &self,
        did: &str,
        key: &SigningKey,
        kem: Option<&[u8; 32]>,
        handle: Option<&str>,
        did_doc: &[u8],
        now_micros: u64,
    ) -> Result<(), WriteError> {
        self.create_account_as(did, key, kem, now_micros, false)?;
        self.set_identity_as(did, handle, did_doc, now_micros, false)
            .map_err(WriteError::Store)
    }

    /// `gated`: refused while writes are closed.
    fn create_account_as(
        &self,
        did: &str,
        key: &SigningKey,
        kem: Option<&[u8; 32]>,
        now_micros: u64,
        gated: bool,
    ) -> Result<Committed, WriteError> {
        if Did::new(did).is_err() {
            return Err(WriteError::InvalidDid);
        }
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if gated {
            crate::power::open_for_writes(&tx).map_err(WriteError::Store)?;
        }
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
        if let Some(kem) = kem {
            crate::space::keep_kem_key(&tx, account, kem)?;
        }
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
        self.announce();
        Ok(Committed {
            seq: Some(seq),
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
    /// its collection, and every blob it refers to must be here, with the
    /// MIME type and size the record gives it. The tree change is checked
    /// by running it backwards, as a relay does, before anything is kept.
    ///
    /// An update to the very record already there changes nothing and is
    /// left out of the commit, as the reference implementation does: a
    /// relay refuses an update whose record is the one it replaces. If
    /// every write is such an update, no commit is made at all.
    ///
    /// If the account's DID document is here, its `#atproto` key must be
    /// the key the store signs with. The store's files must be
    /// their owner's alone, as for keeping a key: one made before stores were
    /// made so is refused until it is put right.
    pub fn write(
        &self,
        did: &str,
        writes: &[RecordWrite<'_>],
        now_micros: u64,
    ) -> Result<Committed, WriteError> {
        self.write_expecting(did, writes, now_micros, &Expect::default())
    }

    /// [`Store::write`], made only if the repo and its records are as
    /// `expect` says.
    pub fn write_expecting(
        &self,
        did: &str,
        writes: &[RecordWrite<'_>],
        now_micros: u64,
        expect: &Expect,
    ) -> Result<Committed, WriteError> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx).map_err(WriteError::Store)?;
        let mut stmt = tx.prepare_cached(
            "SELECT id, did, commit_cid, rev, data_cid, handle, signing_key, did_doc, status
             FROM account WHERE did = ?1",
        )?;
        type Found = (Account, Option<Vec<u8>>, Option<Vec<u8>>, Option<String>);
        let found: Option<Found> = {
            let mut rows = stmt.query([did])?;
            match rows.next()? {
                Some(row) => Some((account_row(row)?, row.get(6)?, row.get(7)?, row.get(8)?)),
                None => None,
            }
        };
        drop(stmt);
        let (account, key, doc, status) = found.ok_or(WriteError::NoSuchAccount)?;
        if status.is_some() {
            return Err(WriteError::Deactivated);
        }
        if let Some(commit) = &expect.commit
            && *commit != account.commit
        {
            return Err(WriteError::Swap(format!(
                "the repo's commit is {}, not {commit}",
                account.commit
            )));
        }
        for (i, wanted) in &expect.records {
            let Some(write) = writes.get(*i) else {
                continue;
            };
            let now = self.record_cid(&account, write.place())?;
            if now != *wanted {
                let (collection, rkey) = write.place();
                return Err(WriteError::Swap(match now {
                    Some(now) => format!("the record at {collection}/{rkey} is {now}"),
                    None => format!("there is no record at {collection}/{rkey}"),
                }));
            }
        }
        let key = key_from_bytes(&key.ok_or(WriteError::NoSigningKey)?)?;
        // With the account's document here, it must name this key: a
        // document that names another, or none that can be read, means no
        // relay can check what is signed.
        if let Some(doc) = doc {
            let doc = Value::decode(&doc)
                .map_err(|_| Error::Corrupt("a stored DID document is malformed"))?;
            if atproto_key(&doc) != Some(key.public()) {
                return Err(WriteError::KeyNotInDocument);
            }
        }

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
            self.check_record(&account, i, collection, record)?;
            records.push(Some(Cid::of_drisl(record)));
        }

        // Updates to the record already there are left out. Not when a path
        // comes twice: the tree refuses that, and leaving one out must not
        // turn a refused batch into an accepted one.
        let mut keep = vec![true; writes.len()];
        if paths.iter().collect::<HashSet<_>>().len() == paths.len() {
            for (i, (write, cid)) in writes.iter().zip(&records).enumerate() {
                if let (RecordWrite::Update { .. }, Some(cid)) = (write, cid)
                    && self.record_cid(&account, write.place())?.as_ref() == Some(cid)
                    && let Some(slot) = keep.get_mut(i)
                {
                    *slot = false;
                }
            }
        }
        if !keep.contains(&true) && !writes.is_empty() {
            return Ok(Committed {
                seq: None,
                commit: account.commit,
                rev: account.rev,
                ops: Vec::new(),
                records,
            });
        }
        let kept = |i: &usize| keep.get(*i).copied().unwrap_or(false);
        let tree_writes: Vec<Write<'_>> = writes
            .iter()
            .zip(&paths)
            .zip(&records)
            .enumerate()
            .filter(|(i, _)| kept(i))
            .map(|(_, ((write, path), cid))| match (write, cid) {
                (RecordWrite::Create { .. }, Some(cid)) => Write::Create { path, cid: *cid },
                (RecordWrite::Update { .. }, Some(cid)) => Write::Update { path, cid: *cid },
                _ => Write::Delete { path },
            })
            .collect();

        let change = apply_writes(&mut self.nodes(&account), Some(&account.data), &tree_writes)
            .map_err(WriteError::Tree)?;
        let rev = Tid::next(Some(account.rev), now_micros, CLOCK_ID).ok_or(WriteError::Clock)?;
        let rev_number = rev_value(rev).ok_or(WriteError::Clock)?;
        let (commit_cid, commit_bytes) = signed(did, rev, change.root, &key);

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
        for (_, (write, cid)) in writes
            .iter()
            .zip(&records)
            .enumerate()
            .filter(|(i, _)| kept(i))
        {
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
        for (_, (write, cid)) in writes
            .iter()
            .zip(&records)
            .enumerate()
            .filter(|(i, _)| kept(i))
        {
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
        self.announce();
        Ok(Committed {
            seq: Some(seq),
            commit: commit_cid,
            rev,
            ops: change.ops,
            records,
        })
    }

    /// Refuses a record that no repo here takes, public or in a space: one
    /// that is not canonical DRISL, a map with its collection for its `$type`,
    /// or that refers to a blob that is not here or is not as it says. `i` is
    /// the position of the write, for what is said of it.
    pub(crate) fn check_record(
        &self,
        account: &Account,
        i: usize,
        collection: &str,
        record: &[u8],
    ) -> Result<(), WriteError> {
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
            let Some((mime, size)) = self.blob_held(account, &found.cid)? else {
                return Err(WriteError::BlobNotFound(i, found.cid));
            };
            if found.mime != mime {
                let given = found.mime;
                return Err(WriteError::BlobDiffers(
                    i,
                    found.cid,
                    BlobDifference::Type { given, held: mime },
                ));
            }
            if let Some(given) = found.size
                && given != size
            {
                return Err(WriteError::BlobDiffers(
                    i,
                    found.cid,
                    BlobDifference::Size { given, held: size },
                ));
            }
        }
        Ok(())
    }

    /// The CID of the record at a place, if there is one.
    fn record_cid(&self, account: &Account, place: (&str, &str)) -> Result<Option<Cid>, Error> {
        let (collection, rkey) = place;
        let bytes: Option<Vec<u8>> = self
            .conn
            .prepare_cached(
                "SELECT cid FROM record WHERE account = ?1 AND collection = ?2 AND rkey = ?3",
            )?
            .query_row((account.id, collection, rkey), |row| row.get(0))
            .optional()?;
        bytes
            .map(|b| Cid::from_bytes(&b).map_err(|_| Error::Corrupt("a stored CID is malformed")))
            .transpose()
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
