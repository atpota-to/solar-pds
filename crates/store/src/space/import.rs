//! Taking in an archive of a repo in a space, as a move does.
//!
//! The records are written under a number that is no repo's (see `rows`), a
//! few hundred in each transaction, over a connection of their own. Nobody
//! reads them there. One short transaction then sees that the repo has not been
//! written to meanwhile, and points it at them. So the store is never held for
//! longer than a batch takes, and an archive that turns out to be no good at
//! its last byte has changed nothing.
//!
//! An archive that fits into one batch is one transaction in all, and is
//! written only once all of it is known to be good.
//!
//! What is taken in is the records. The archive's revision is not taken over,
//! nor is there a log of what changed: whoever follows the repo sees a revision
//! from which the log does not go back, and reads it as a whole.

use super::repo::{next_rev, published, space_number, too_long};
use super::same::{SameAt, Settings, keep};
use super::{SpaceCommitted, SpaceError, links, repo, rows, schema};
use crate::{Account, Error, Store, rev_value};
use rusqlite::{Transaction, TransactionBehavior};
use solarpds_drisl::{Cid, MAX_DEPTH, Value};
use solarpds_repo::{blob_refs, record_type};
use solarpds_space::star::{self, Item, LIMITS, Reader, StarError};
use solarpds_space::{
    Commit, CommitError, MEMBER_COLLECTION, Member, POLICY_COLLECTION, POLICY_RKEY, Policy,
    SetHash, member_rkey,
};
use solarpds_syntax::{Did, RepoPath, SpaceRef, Tid};
use std::collections::BTreeSet;
use std::fmt;
use std::io::{ErrorKind, Read};
use std::time::{Duration, Instant};

/// The most records one transaction stages.
const STAGE_RECORDS: usize = 500;

/// How many bytes of records are enough for one, however few they are. This is
/// also what is held of the archive at most, but for one record more.
const STAGE_BYTES: usize = 256 * 1024;

/// How much of the archive is read at a time, in bytes.
const CHUNK: usize = 32 * 1024;

/// How far ahead of the clock an archive's revision may be, in microseconds:
/// the five minutes a space's host allows a repo's. One that is further would
/// have every later write to the repo refused by the hosts of others until its
/// time has come.
const MAX_AHEAD_MICROS: u64 = 5 * 60 * 1_000_000;

/// How much may be stored beyond twice what was sent, in bytes: see
/// [`ArchiveError::TooMuchRepetition`].
const REPETITION_SLACK: u64 = 1024 * 1024;

/// How long an import waits for somebody else to be done writing: longer than
/// a write does, since all that has come would be lost.
const WAIT: Duration = Duration::from_secs(60);

/// How many characters of a name from an archive are said back.
const SAID_BACK: usize = 200;

/// Whose repo an archive is of, and at which revision, as it says itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveHead {
    /// The account.
    pub did: String,
    /// The space.
    pub space: String,
    /// The revision.
    pub rev: Tid,
    /// The digest its records have to come to.
    pub data: [u8; 32],
}

/// Why an archive of a repo in a space is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    /// It is no archive that can be read, or not all of one.
    Star(StarError),
    /// What it says of itself is not whose repo it is of.
    Commit(CommitError),
    /// It is of another account's repo.
    WrongRepo {
        /// Whose, as it says.
        found: String,
    },
    /// It is of a repo in another space.
    WrongSpace {
        /// Which, as it says.
        found: String,
    },
    /// What it has under this name is not a record, or no record can have the
    /// name.
    NotARecord(String),
    /// The record of this name is nested more than [`MAX_DEPTH`] deep.
    TooDeep(String),
    /// The record of this name says that it is of another collection's type.
    WrongType(String),
    /// Its records are not those its commit is of: one is missing, or changed,
    /// or there is one too many.
    WrongDigest,
    /// Its records name blobs so often that keeping note of each would take
    /// more than twice the size of what was sent. A small archive could fill
    /// the disk that way.
    TooMuchRepetition,
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchiveError::Star(e) => write!(f, "{e}"),
            ArchiveError::Commit(e) => write!(f, "{e}"),
            ArchiveError::WrongRepo { found } => {
                write!(f, "The archive is of the repo of {found}.")
            }
            ArchiveError::WrongSpace { found } => {
                write!(f, "The archive is of a repo in another space, {found}.")
            }
            ArchiveError::NotARecord(path) => write!(
                f,
                "What the archive has under {path:?} is not a record, or no record can have that \
                 name."
            ),
            ArchiveError::TooDeep(path) => write!(
                f,
                "The archive's record {path} is nested more than {MAX_DEPTH} deep, which is more \
                 than is taken here."
            ),
            ArchiveError::WrongType(path) => write!(
                f,
                "The archive's record {path} has a \"$type\" that is not its collection."
            ),
            ArchiveError::WrongDigest => f.write_str(
                "The archive's records are not those its commit is of: some are missing, changed \
                 or too many.",
            ),
            ArchiveError::TooMuchRepetition => f.write_str(
                "The archive's records name blobs too many times for all of it to be kept safely.",
            ),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl From<ArchiveError> for SpaceError {
    fn from(e: ArchiveError) -> Self {
        SpaceError::Archive(e)
    }
}

impl From<StarError> for SpaceError {
    fn from(e: StarError) -> Self {
        SpaceError::Archive(ArchiveError::Star(e))
    }
}

/// Reads an archive to its end, or until `each` says no. `each` is given every
/// item in turn, and how many bytes have come in all.
fn read_archive(
    input: &mut dyn Read,
    each: &mut dyn FnMut(Item<'_>, u64) -> Result<bool, SpaceError>,
) -> Result<(), SpaceError> {
    let mut reader = Reader::new(LIMITS);
    let mut chunk = vec![0; CHUNK];
    let mut received = 0u64;
    loop {
        let n = match input.read(&mut chunk) {
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(Error::Io(e).into()),
        };
        let Some(piece) = chunk.get(..n).filter(|piece| !piece.is_empty()) else {
            break;
        };
        received += piece.len() as u64;
        reader.feed(piece);
        while let Some(item) = reader.next()? {
            if !each(item, received)? {
                return Ok(());
            }
        }
    }
    Ok(reader.finish()?)
}

/// Reads whose repo an archive is of from its beginning, before anything is
/// done with it: by that a caller knows whether it may be taken in. It reads a
/// little further than that, so a file has to be read from its start again.
pub fn archive_head(input: &mut dyn Read) -> Result<ArchiveHead, SpaceError> {
    let mut head = None;
    read_archive(input, &mut |item, _| {
        if let Item::Meta(meta) = item {
            head = Some(ArchiveHead::read(meta)?);
        }
        Ok(false)
    })?;
    Ok(head.ok_or(StarError::CutShort)?)
}

/// Reads an archive to its end and says whether it is whole: that each record in
/// it is one, and that all of them come to the digest its commit has. Nothing is
/// done with it. This is for a caller that is not going to take it in and has to
/// say which is wrong, the archive or that it was sent here.
///
/// What it gives is the digest of the records without those that only a server
/// itself writes, of the policy and the members of a space. Two servers have
/// taken the same from an account if they agree on that, however each of them
/// writes the others.
pub fn archive_whole(input: &mut dyn Read) -> Result<[u8; 32], SpaceError> {
    let (mut head, mut all, mut written) = (None, SetHash::empty(), SetHash::empty());
    read_archive(input, &mut |item, _| {
        match item {
            Item::Meta(meta) => head = Some(ArchiveHead::read(meta)?),
            Item::Pair { key, value } => {
                let (path, cid) = record_at(key, value)?;
                all.add(path.as_str(), &cid).map_err(too_long)?;
                if !published(path.as_str()) {
                    written.add(path.as_str(), &cid).map_err(too_long)?;
                }
            }
            Item::End => {}
        }
        Ok(true)
    })?;
    match head {
        Some(head) if head.data == all.data() => Ok(written.data()),
        Some(_) => Err(ArchiveError::WrongDigest.into()),
        None => Err(StarError::CutShort.into()),
    }
}

/// Reads what an archive has of a repo, if it is the account's in this space, with a
/// revision that is not further ahead of `now_micros` than one may be.
fn head_of(
    meta: &[u8],
    account: &Account,
    space: SpaceRef<'_>,
    now_micros: u64,
) -> Result<ArchiveHead, SpaceError> {
    let head = ArchiveHead::read(meta)?;
    if head.did != account.did {
        return Err(ArchiveError::WrongRepo { found: head.did }.into());
    }
    if head.space != space.as_str() {
        return Err(ArchiveError::WrongSpace { found: head.space }.into());
    }
    if head.rev.timestamp_micros() > now_micros.saturating_add(MAX_AHEAD_MICROS) {
        return Err(SpaceError::FutureRev);
    }
    Ok(head)
}

/// The same as [`record_at`], of a record that does not say it is of another
/// collection.
fn record_of_its_type<'a>(
    key: &'a [u8],
    value: &[u8],
) -> Result<(RepoPath<'a>, Cid), ArchiveError> {
    let (path, cid) = record_at(key, value)?;
    match record_type(value) {
        Ok(None) => Ok((path, cid)),
        Ok(Some(kind)) if kind == path.collection() => Ok((path, cid)),
        _ => Err(ArchiveError::WrongType(path.as_str().to_owned())),
    }
}

/// What an archive has under a key, if it is a record and has a record's name.
fn record_at<'a>(key: &'a [u8], value: &[u8]) -> Result<(RepoPath<'a>, Cid), ArchiveError> {
    star::record(key, value).map_err(|e| {
        let name = String::from_utf8_lossy(key);
        let name = name.chars().take(SAID_BACK).collect();
        match e {
            StarError::TooDeep => ArchiveError::TooDeep(name),
            _ => ArchiveError::NotARecord(name),
        }
    })
}

impl ArchiveHead {
    /// Reads it from the archive's metadata.
    fn read(meta: &[u8]) -> Result<ArchiveHead, ArchiveError> {
        let commit = Commit::from_star_meta(meta).map_err(ArchiveError::Commit)?;
        Ok(ArchiveHead {
            did: commit.repo.as_str().to_owned(),
            space: commit.space.as_str().to_owned(),
            rev: commit.rev,
            data: commit.data,
        })
    }
}

/// The time, as it goes on from what the caller said it was: an import can take
/// minutes.
#[derive(Debug, Clone, Copy)]
struct Clock {
    /// What the caller said.
    said: u64,
    /// When that was.
    at: Instant,
}

impl Clock {
    fn now_micros(&self) -> u64 {
        let since = u64::try_from(self.at.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.said.saturating_add(since)
    }
}

/// A record that has come and has still to be written.
struct Arrived {
    path: String,
    cid: Cid,
    bytes: Vec<u8>,
}

/// An import under way.
struct Import<'s> {
    store: &'s Store,
    account: &'s Account,
    clock: Clock,
    /// The number what has been staged is under, once anything has been.
    rows: Option<i64>,
    /// What has come since.
    waiting: Vec<Arrived>,
    /// How many bytes that is.
    waiting_bytes: usize,
    /// The address of the server it comes from, or nothing.
    server: &'s str,
    /// The set hash of every record in the archive.
    all: SetHash,
    /// That of those that are kept, once one is not.
    kept: Option<SetHash>,
    /// How many bytes have come.
    received: u64,
    /// How many are stored, as far as an archive could make them more.
    stored: u64,
}

impl Store {
    /// Takes in an archive of the account's repo in a space, in the place of
    /// what the repo has. Its revision then is later than the archive's, than
    /// the one it had here and than the clock, so that nobody who followed
    /// either of them misses it. The account need not be active: one that is
    /// being moved in is not yet.
    ///
    /// Everything is checked before anything changes: the archive's form, its
    /// order, that each record is one and is what its place says, and at the
    /// end that all of them come to the digest the archive's commit has. If the
    /// repo is written to here while the archive comes in, that is
    /// [`SpaceError::Overtaken`]. An import that fails leaves the repo as it
    /// was, and clears away what it had staged. Blobs that the records name are
    /// held from then on, and are to be brought by
    /// [`Store::add_blob`](crate::Store::add_blob): see
    /// [`Store::space_missing_blobs`].
    ///
    /// A record without a `$type` is taken, since servers have let some in.
    /// Records that only a server itself writes, of the policy and the members
    /// of a space, are left out of any repo. In that of the space's authority
    /// they are written anew, from the policy and the members that the space
    /// has here; so the space itself has to be here first.
    ///
    /// The host of the space is owed word of it, once the account is active.
    /// If that host is this server, and the account is active or the authority
    /// itself, it has it already.
    ///
    /// This takes as long as the archive is, and is best done over a connection
    /// of its own, from [`Store::another`]. How large an archive may be is for
    /// the caller to say. While others wait to write, they wait for no more than
    /// one batch.
    pub fn space_import_repo(
        &mut self,
        account: &Account,
        space: SpaceRef<'_>,
        input: &mut dyn Read,
        now_micros: u64,
    ) -> Result<SpaceCommitted, SpaceError> {
        self.space_import_repo_from(account, space, input, "", now_micros)
    }

    /// The same of an archive that came from the server at this address: see
    /// [`SameAt::server`]. If the account is not active here, the repo is then the
    /// same at both, and it is kept that it is.
    pub fn space_import_repo_from(
        &mut self,
        account: &Account,
        space: SpaceRef<'_>,
        input: &mut dyn Read,
        server: &str,
        now_micros: u64,
    ) -> Result<SpaceCommitted, SpaceError> {
        self.check_private()?;
        // Asked now as well as in each transaction, so as not to read a large
        // archive for nothing.
        crate::power::open_for_writes(&self.conn)?;
        self.conn.busy_timeout(WAIT).map_err(Error::from)?;
        let done = self.take_repo_in(account, space, input, server, now_micros);
        self.conn
            .busy_timeout(crate::schema::WAIT)
            .map_err(Error::from)?;
        done
    }

    /// Reads an archive to its end and says whether [`Store::space_import_repo_from`]
    /// would take it in: whether it is of the account's repo in this space, and whole,
    /// and each record in it is one that is taken. Nothing is done with it. This is for
    /// a caller that has something else to change before that, and does not want to
    /// have changed it for an archive that is no good.
    ///
    /// Whether its records name blobs too many times is seen only by taking it in.
    pub fn space_repo_fits(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        input: &mut dyn Read,
        now_micros: u64,
    ) -> Result<(), SpaceError> {
        let (mut head, mut all) = (None, SetHash::empty());
        read_archive(input, &mut |item, _| {
            match item {
                Item::Meta(meta) => head = Some(head_of(meta, account, space, now_micros)?),
                Item::Pair { key, value } => {
                    let (path, cid) = record_of_its_type(key, value)?;
                    all.add(path.as_str(), &cid).map_err(too_long)?;
                }
                Item::End => {}
            }
            Ok(true)
        })?;
        match head {
            Some(head) if head.data == all.data() => Ok(()),
            Some(_) => Err(ArchiveError::WrongDigest.into()),
            None => Err(StarError::CutShort.into()),
        }
    }

    /// Takes an archive in, once it is known that it may be done.
    fn take_repo_in(
        &mut self,
        account: &Account,
        space: SpaceRef<'_>,
        input: &mut dyn Read,
        server: &str,
        now_micros: u64,
    ) -> Result<SpaceCommitted, SpaceError> {
        let mut import = Import {
            store: self,
            account,
            clock: Clock {
                said: now_micros,
                at: Instant::now(),
            },
            rows: None,
            waiting: Vec::new(),
            waiting_bytes: 0,
            server,
            all: SetHash::empty(),
            kept: None,
            received: 0,
            stored: 0,
        };
        let done = import.run(space, input);
        let (staged, now) = (import.rows, import.clock.now_micros());
        // What the repo had before, or what was staged for nothing.
        match (&done, staged) {
            (Ok(_), _) => self.announce(),
            // If this fails the rows are cleared once they have been left alone
            // for long enough.
            (Err(_), Some(rows)) => _ = self.leave_rows(account, rows),
            (Err(_), None) => return done,
        }
        self.clear_all_spare_rows(now);
        done
    }
}

impl Import<'_> {
    /// All of it, but for the clearing up.
    fn run(
        &mut self,
        space: SpaceRef<'_>,
        input: &mut dyn Read,
    ) -> Result<SpaceCommitted, SpaceError> {
        self.store.own_policy(self.account, space)?;
        let before = self.store.space_head(self.account, space)?;
        let before = before.map(|head| head.rev);
        let mut head = None;
        read_archive(input, &mut |item, received| {
            self.received = received;
            match item {
                Item::Meta(meta) => {
                    let now = self.clock.now_micros();
                    head = Some(head_of(meta, self.account, space, now)?);
                }
                Item::Pair { key, value } => self.take(key, value)?,
                Item::End => {}
            }
            Ok(true)
        })?;
        let head = head.ok_or(StarError::CutShort)?;
        if self.all.data() != head.data {
            return Err(ArchiveError::WrongDigest.into());
        }
        self.finish(space, before, &head)
    }

    /// Takes one record.
    fn take(&mut self, key: &[u8], value: &[u8]) -> Result<(), SpaceError> {
        let (path, cid) = record_of_its_type(key, value)?;
        let left_out = published(path.as_str());
        if left_out && self.kept.is_none() {
            self.kept = Some(self.all.clone());
        }
        self.all.add(path.as_str(), &cid).map_err(too_long)?;
        if left_out {
            return Ok(());
        }
        if let Some(kept) = &mut self.kept {
            kept.add(path.as_str(), &cid).map_err(too_long)?;
        }
        self.waiting_bytes += path.as_str().len() + value.len();
        self.waiting.push(Arrived {
            path: path.as_str().to_owned(),
            cid,
            bytes: value.to_vec(),
        });
        if self.waiting.len() >= STAGE_RECORDS || self.waiting_bytes >= STAGE_BYTES {
            self.stage()?;
        }
        Ok(())
    }

    /// Writes what has come under the import's own number, in a transaction of
    /// its own.
    fn stage(&mut self) -> Result<(), SpaceError> {
        let began = Instant::now();
        let tx = Transaction::new_unchecked(&self.store.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        schema::ensure(&tx)?;
        let rows = self.number(&tx)?;
        self.write_waiting(&tx, rows)?;
        tx.commit()?;
        self.rows = Some(rows);
        rows::let_others_in(began.elapsed());
        Ok(())
    }

    /// The number to write under. If what was under it has been cleared away,
    /// as after an hour in which nothing came, there is nothing to go on from.
    fn number(&self, tx: &Transaction<'_>) -> Result<i64, SpaceError> {
        let now = self.clock.now_micros();
        match self.rows {
            None => Ok(rows::begin(tx, self.account.id, now)?),
            Some(rows) if rows::at_work(tx, rows, now)? => Ok(rows),
            Some(_) => Err(SpaceError::Overtaken),
        }
    }

    /// Writes the records that wait, and what blobs they name.
    fn write_waiting(&mut self, tx: &Transaction<'_>, rows: i64) -> Result<(), SpaceError> {
        for record in self.waiting.drain(..) {
            put_record(tx, rows, &record.path, &record.cid, &record.bytes)?;
            self.stored += record.bytes.len() as u64;
            let mut named = BTreeSet::new();
            for found in blob_refs(&record.bytes).unwrap_or_default() {
                // Of two that name one blob the first counts, as in a write.
                if named.insert(found.cid) {
                    links::note(tx, self.account.id, rows, &record.path, &found)?;
                    self.stored += links::row_len(&record.path, &found);
                }
            }
        }
        self.waiting_bytes = 0;
        let allowed = self.received.saturating_mul(2);
        if self.stored > allowed.saturating_add(REPETITION_SLACK) {
            return Err(ArchiveError::TooMuchRepetition.into());
        }
        Ok(())
    }

    /// Writes what is left, and puts all of it in the repo's place, in one
    /// transaction. `before` is the revision the repo had when this began.
    fn finish(
        &mut self,
        space: SpaceRef<'_>,
        before: Option<Tid>,
        head: &ArchiveHead,
    ) -> Result<SpaceCommitted, SpaceError> {
        let (store, account) = (self.store, self.account);
        let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        schema::ensure(&tx)?;
        let had = store.space_head(account, space)?;
        if had.as_ref().map(|head| head.rev) != before {
            return Err(SpaceError::Overtaken);
        }
        let own = store.own_policy(account, space)?;
        let active = store.account_status(account)?.is_none();
        // One that is being moved in may have been in more spaces than that,
        // and nobody is told of them before it is active.
        if had.is_none() && active && !store.judged_here(&tx, space)? {
            store.room_for_unheard(&tx, account)?;
        }

        let rows = self.number(&tx)?;
        self.write_waiting(&tx, rows)?;
        let mut hash = self.kept.take().unwrap_or_else(|| self.all.clone());
        let number = space_number(&tx, space)?;
        if !active {
            // Its own settings came first, if it has any here.
            let known = store.space_same(account, space)?;
            let same = SameAt {
                server: self.server.to_owned(),
                went: false,
                settings: known
                    .filter(|known| known.server == self.server)
                    .map_or(Settings::Not, |known| known.settings),
                here: hash.data(),
                there: Some((head.rev, head.data)),
            };
            keep(&tx, account.id, number, &same)?;
        }
        if let Some(policy) = &own {
            publish(&tx, number, rows, policy, &mut hash)?;
        }
        repo::keep_state(&tx, rows, &hash)?;
        rows::take(&tx, account.id, had.as_ref().map(|head| head.rows), rows)?;

        let latest = before.max(Some(head.rev)).and_then(rev_value);
        let (rev, rev_number) = next_rev(latest, self.clock.now_micros())?;
        let data = hash.data();
        tx.prepare_cached(
            "INSERT INTO space_repo
               (space, account, rows, rev, data, ops, floor)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?4)
             ON CONFLICT (account, space) DO UPDATE SET rows = excluded.rows,
               rev = excluded.rev, data = excluded.data, ops = 0, floor = excluded.floor,
               told = NULL, owed_since = NULL, tries = 0",
        )?
        .execute((number, account.id, rows, rev_number, data.as_slice()))?;
        let repo = match &had {
            Some(had) => had.repo,
            None => tx.last_insert_rowid(),
        };
        let mut done = SpaceCommitted {
            repo,
            rev,
            data,
            cids: Vec::new(),
            step: None,
            told: false,
            first: had.is_none(),
        };
        if active || own.is_some() {
            store.note_writer(&tx, space, &account.did, &mut done, self.clock.now_micros())?;
        }
        tx.commit()?;
        self.rows = None;
        Ok(done)
    }
}

/// Writes one record under a number.
fn put_record(
    tx: &Transaction<'_>,
    rows: i64,
    path: &str,
    cid: &Cid,
    bytes: &[u8],
) -> Result<(), Error> {
    tx.prepare_cached("INSERT INTO space_record (repo, path, cid, bytes) VALUES (?1, ?2, ?3, ?4)")?
        .execute((rows, path, cid.as_bytes().as_slice(), bytes))?;
    Ok(())
}

/// Writes the records that a space's policy has its settings published as, from
/// those settings, under a number that has none of them.
fn publish(
    tx: &Transaction<'_>,
    space: i64,
    rows: i64,
    policy: &Policy,
    hash: &mut SetHash,
) -> Result<(), Error> {
    let mut put = |collection: &str, rkey: &str, record: &Value| -> Result<(), Error> {
        let path = format!("{collection}/{rkey}");
        // A DID longer than a record key may be has no place to be published
        // in.
        if RepoPath::new(&path).is_err() {
            return Ok(());
        }
        let mut bytes = Vec::new();
        if !record.encode(&mut bytes) {
            return Err(Error::Corrupt("a space's settings cannot be written"));
        }
        let cid = Cid::of_drisl(&bytes);
        hash.add(&path, &cid).map_err(too_long)?;
        put_record(tx, rows, &path, &cid, &bytes)
    };
    if let Some(record) = policy.record() {
        put(POLICY_COLLECTION, POLICY_RKEY, &record)?;
    }
    if !policy.publishes_members() {
        return Ok(());
    }
    let mut stmt =
        tx.prepare_cached("SELECT did, read, write FROM space_member WHERE space = ?1")?;
    let mut members = stmt.query([space])?;
    while let Some(row) = members.next()? {
        let did = super::read::text_at(row, 0)?;
        let did = Did::new(did).map_err(|_| Error::Corrupt("a stored member's DID"))?;
        let member = Member {
            read: row.get(1)?,
            write: row.get(2)?,
        };
        put(MEMBER_COLLECTION, &member_rkey(did), &member.record())?;
    }
    Ok(())
}
