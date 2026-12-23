//! A repo in a space: writing to it, and its head.

use super::{Bound, SpaceCommitted, SpaceError, SpaceHead, SpaceWrite, links, oplog, rows, schema};
use crate::{Account, Error, Record, Store, WriteError, cid_column, rev_column, rev_value};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::Cid;
use solarpds_space::{Policy, SetHash, reserved};
use solarpds_syntax::{Nsid, RepoPath, SpaceRef, Tid};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// The most writes a client can have in one commit: as many as in a public
/// repo.
pub const MAX_SPACE_WRITES: usize = 200;

/// The largest record a space takes, in bytes: 1 MiB, as the reference PDS
/// allows. There is no firehose here for a commit to fit into.
pub const MAX_SPACE_RECORD: usize = 1024 * 1024;

/// How many repos an account can have in spaces elsewhere whose hosts have
/// never taken word of them. Anybody can name a space that is not there, and
/// each such repo would be tried again and again.
pub const MAX_UNHEARD: i64 = 256;

/// How many rows left behind a write clears away in passing.
const CLEAR_PER_WRITE: i64 = 64;

/// The clock identifier in the revisions of repos. A space's own have another,
/// [`SPACE_CLOCK_ID`](super::host::SPACE_CLOCK_ID).
const CLOCK_ID: u16 = 0;

/// What `space_repo` says of a repo that is to be written to.
struct Row {
    id: i64,
    rows: i64,
    rev: i64,
    data: [u8; 32],
    ops: i64,
    floor: Option<i64>,
    told: Option<i64>,
}

/// A record's place, as a commit goes along.
struct Place<'w> {
    /// The row there was before, and its CID.
    before: Option<(i64, Cid)>,
    /// What is there after the writes so far.
    now: Option<Cid>,
    /// The bytes that are, if a write brought them.
    bytes: Option<&'w [u8]>,
}

/// What a commit does to a repo's head and log.
struct Head {
    rev: i64,
    data: [u8; 32],
    ops: i64,
    floor: Option<i64>,
}

/// The digest of a repo with nothing in it.
pub(super) fn empty_data() -> [u8; 32] {
    SetHash::empty().data()
}

/// 32 bytes from a column.
pub(super) fn digest_column(bytes: &[u8]) -> Result<[u8; 32], Error> {
    bytes
        .try_into()
        .map_err(|_| Error::Corrupt("a stored digest is not 32 bytes"))
}

/// The store's number for a space, if it has one.
pub(super) fn space_id(tx: &Transaction<'_>, space: SpaceRef<'_>) -> Result<Option<i64>, Error> {
    Ok(tx
        .prepare_cached("SELECT id FROM space WHERE uri = ?1")?
        .query_row([space.as_str()], |row| row.get(0))
        .optional()?)
}

/// The same, given one if it has none: what is kept of a space elsewhere is
/// its reference alone.
pub(super) fn space_number(tx: &Transaction<'_>, space: SpaceRef<'_>) -> Result<i64, Error> {
    if let Some(id) = space_id(tx, space)? {
        return Ok(id);
    }
    tx.prepare_cached("INSERT INTO space (uri) VALUES (?1)")?
        .execute([space.as_str()])?;
    Ok(tx.last_insert_rowid())
}

/// The set hash of the rows under a number.
pub(super) fn state(conn: &Connection, rows: i64) -> Result<SetHash, Error> {
    let found: Option<Option<SetHash>> = conn
        .prepare_cached("SELECT state FROM space_state WHERE repo = ?1")?
        .query_row([rows], |row| {
            Ok(SetHash::from_bytes(row.get_ref(0)?.as_blob()?))
        })
        .optional()?;
    match found {
        Some(Some(state)) => Ok(state),
        Some(None) => Err(Error::Corrupt("a repo's set hash is not 2,048 bytes")),
        None => Ok(SetHash::empty()),
    }
}

/// Keeps a set hash. An empty repo has no row.
pub(super) fn keep_state(tx: &Transaction<'_>, rows: i64, state: &SetHash) -> Result<(), Error> {
    if state.as_bytes().iter().all(|byte| *byte == 0) {
        tx.prepare_cached("DELETE FROM space_state WHERE repo = ?1")?
            .execute([rows])?;
    } else {
        tx.prepare_cached("INSERT OR REPLACE INTO space_state (repo, state) VALUES (?1, ?2)")?
            .execute((rows, state.as_bytes().as_slice()))?;
    }
    Ok(())
}

/// A set hash can only refuse a path longer than any that is a path.
pub(super) fn too_long(_: solarpds_space::TooLong) -> Error {
    Error::Corrupt("a record's path is too long for its repo's set hash")
}

/// The path that comes after every path of a collection, and before that of
/// any other: `0` is the character after `/`.
pub(super) fn after_collection(collection: &str) -> String {
    format!("{collection}0")
}

/// Whether a record is one the authority's policy or members are published
/// as.
pub(super) fn published(path: &str) -> bool {
    RepoPath::new(path)
        .and_then(|path| Nsid::new(path.collection()))
        .is_ok_and(reserved)
}

impl Store {
    /// Writes to the account's repo in a space, all or nothing. `None` if the
    /// writes come to no operation, as one that deletes what is not there may:
    /// then nothing is changed, and nothing is made.
    ///
    /// Each write sees what the ones before it did, and one commit has an
    /// operation for each. An update to the record already there is an
    /// operation too, and makes a commit: it is how a writer that was taken out
    /// of a space's set of writers comes back.
    ///
    /// Whether there is such a space is asked only if the account is its
    /// authority. For anybody else a write goes ahead and says nothing about
    /// it, even if its authority is here: the answer would tell them.
    ///
    /// Unless [`SpaceCommitted::told`], the space's host has still to hear of
    /// it. That is on disk with the commit.
    pub fn space_write(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        writes: &[SpaceWrite<'_>],
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        if writes.len() > MAX_SPACE_WRITES {
            return Err(SpaceError::TooMany(Bound::Writes));
        }
        for (i, write) in writes.iter().enumerate() {
            if published(write.path().as_str()) {
                return Err(SpaceError::Reserved(i));
            }
        }
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if self.account_status(account)?.is_some() {
            return Err(SpaceError::Write(WriteError::Deactivated));
        }
        let policy = self.own_policy(account, space)?;
        if policy != Some(Policy::Personal)
            && writes.iter().any(|write| write.record().is_some())
            && !self.spaces_on(account)?
        {
            return Err(SpaceError::SpacesOff);
        }
        schema::ensure(&tx)?;
        let done = self.write_in(&tx, account, space, writes, now_micros)?;
        if done.is_none() {
            // The tables, if this made them, are not needed yet either.
            return Ok(None);
        }
        rows::clear_some(&tx, now_micros, CLEAR_PER_WRITE)?;
        tx.commit()?;
        self.settled(done.as_ref());
        Ok(done)
    }

    /// Empties the account's repo in a space, but for the records that the
    /// policy and the members of a space of its own are published as. `None`
    /// if there is nothing to delete.
    ///
    /// `may_delete` is asked of each collection there are records in, and one
    /// refusal refuses the whole.
    ///
    /// The log of operations is emptied too: whoever follows the repo reads
    /// what is left of it as a whole.
    pub fn space_clear(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        may_delete: &dyn Fn(Nsid<'_>) -> bool,
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if self.account_status(account)?.is_some() {
            return Err(SpaceError::Write(WriteError::Deactivated));
        }
        self.own_policy(account, space)?;
        if !schema::present(&tx)? {
            return Ok(None);
        }
        let Some(mut done) = self.clear_in(&tx, account, space, may_delete, now_micros)? else {
            return Ok(None);
        };
        self.note_writer(&tx, space, &account.did, &mut done, now_micros)?;
        tx.commit()?;
        self.settled(Some(&done));
        self.clear_spare_rows(now_micros);
        Ok(Some(done))
    }

    /// What follows a commit to a repo in a space, once it is on disk.
    pub(super) fn settled(&self, done: Option<&SpaceCommitted>) {
        if let Some(done) = done {
            // The row now says what was remembered.
            self.told.forget(done.repo);
        }
        self.announce();
    }

    /// The policy of a space the account is the authority of; `None` if it is
    /// somebody else's. An error if it is the account's own and is not there:
    /// the one case in which a write asks.
    pub(super) fn own_policy(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<Option<Policy>, SpaceError> {
        if space.authority().as_str() != account.did {
            return Ok(None);
        }
        let hosted = self.hosted_space(space)?;
        match hosted.as_ref().and_then(super::Hosted::policy) {
            Some(policy) => Ok(Some(policy.clone())),
            None => Err(SpaceError::NoSpace),
        }
    }

    /// Writes to a repo in the caller's transaction, and tells the space's own
    /// half if that is here: [`Store::commit_in`], then
    /// [`Store::note_writer`]. After the transaction has been committed the
    /// caller calls [`Store::settled`].
    pub(super) fn write_in(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
        space: SpaceRef<'_>,
        writes: &[SpaceWrite<'_>],
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        let mut done = self.commit_in(tx, account, space, writes, now_micros)?;
        if let Some(done) = &mut done {
            self.note_writer(tx, space, &account.did, done, now_micros)?;
        }
        Ok(done)
    }

    /// Writes to a repo inside the caller's transaction, which holds the write
    /// lock and has made the tables. The caller rolls it back if this fails.
    ///
    /// It asks nothing of who is writing: not whether the account is active,
    /// not whether the space is there, not how many writes there are, nor
    /// whether they are to a collection only the server writes. The authority's
    /// half uses it for the records of those.
    pub(super) fn commit_in(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
        space: SpaceRef<'_>,
        writes: &[SpaceWrite<'_>],
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        let had = self.repo_row(tx, account, space)?;

        // What the writes come to. Nothing is changed until all are known to
        // be good.
        let mut places: BTreeMap<&str, Place<'_>> = BTreeMap::new();
        let mut ops: Vec<oplog::NewOp<'_>> = Vec::with_capacity(writes.len());
        let mut cids = Vec::with_capacity(writes.len());
        for (i, write) in writes.iter().enumerate() {
            let path = write.path();
            let place = match places.entry(path.as_str()) {
                Entry::Occupied(place) => place.into_mut(),
                Entry::Vacant(vacant) => {
                    let before = match &had {
                        Some(had) => record_at(tx, had.rows, path.as_str())?,
                        None => None,
                    };
                    vacant.insert(Place {
                        now: before.as_ref().map(|(_, cid)| *cid),
                        before,
                        bytes: None,
                    })
                }
            };
            match (write, place.now) {
                (SpaceWrite::Create { .. }, Some(_)) => return Err(SpaceError::RecordExists(i)),
                (SpaceWrite::Delete { or_nothing, .. }, None) if *or_nothing => {
                    cids.push(None);
                    continue;
                }
                (SpaceWrite::Update { .. } | SpaceWrite::Delete { .. }, None) => {
                    return Err(SpaceError::NoRecord(i));
                }
                _ => {}
            }
            let cid = match write.record() {
                Some(record) => {
                    if record.len() > MAX_SPACE_RECORD {
                        return Err(SpaceError::Write(WriteError::InvalidRecord(
                            i,
                            format!("the record is larger than {MAX_SPACE_RECORD} bytes"),
                        )));
                    }
                    self.check_record(account, i, path.collection(), record)?;
                    Some(Cid::of_drisl(record))
                }
                None => None,
            };
            ops.push((path.as_str(), cid, place.now));
            cids.push(cid);
            place.now = cid;
            place.bytes = write.record();
        }
        if ops.is_empty() {
            return Ok(None);
        }

        let was_empty = had.as_ref().is_none_or(|had| had.data == empty_data());
        let had = match had {
            Some(had) => had,
            None => self.new_repo(tx, account, space)?,
        };
        let (rev, rev_number) = next_rev(Some(had.rev), now_micros)?;
        let data = self.apply(tx, account.id, &had, &places)?;
        let (count, trimmed) = oplog::append(tx, had.rows, rev_number, &ops, had.ops, now_micros)?;
        let head = Head {
            rev: rev_number,
            data,
            ops: count,
            floor: trimmed.max(had.floor),
        };
        self.move_head(tx, &had, had.rows, &head)?;
        Ok(Some(SpaceCommitted {
            repo: had.id,
            rev,
            data,
            cids,
            step: None,
            told: false,
            first: was_empty && data != empty_data(),
        }))
    }

    /// Puts the last state of each place in the tables, and says what the
    /// repo's digest is then.
    fn apply(
        &self,
        tx: &Transaction<'_>,
        account: i64,
        had: &Row,
        places: &BTreeMap<&str, Place<'_>>,
    ) -> Result<[u8; 32], Error> {
        let changed = |place: &Place<'_>| place.before.as_ref().map(|(_, cid)| *cid) != place.now;
        if !places.values().any(changed) {
            return Ok(had.data);
        }
        let mut hash = state(tx, had.rows)?;
        let mut gone = BTreeSet::new();
        for (path, place) in places {
            if !changed(place) {
                continue;
            }
            if let Some((_, before)) = &place.before {
                hash.remove(path, before).map_err(too_long)?;
            }
            if let Some(now) = &place.now {
                hash.add(path, now).map_err(too_long)?;
            }
            let cid = place.now.as_ref().map(|cid| cid.as_bytes().as_slice());
            match (&place.before, cid.zip(place.bytes)) {
                (Some((row, _)), Some((cid, bytes))) => {
                    tx.prepare_cached(
                        "UPDATE space_record SET cid = ?2, bytes = ?3 WHERE id = ?1",
                    )?
                    .execute((row, cid, bytes))?;
                }
                (Some((row, _)), None) => {
                    tx.prepare_cached("DELETE FROM space_record WHERE id = ?1")?
                        .execute([row])?;
                }
                (None, Some((cid, bytes))) => {
                    tx.prepare_cached(
                        "INSERT INTO space_record (repo, path, cid, bytes) VALUES (?1, ?2, ?3, ?4)",
                    )?
                    .execute((had.rows, path, cid, bytes))?;
                }
                (None, None) => {}
            }
            links::set(tx, account, had.rows, path, place.bytes, &mut gone)?;
        }
        links::let_go(tx, account, had.rows, &gone)?;
        keep_state(tx, had.rows, &hash)?;
        Ok(hash.data())
    }

    /// Empties a repo inside the caller's transaction, by giving it a new
    /// number with only what is kept copied to it. `None` if there is nothing
    /// to delete. What was under the old number is cleared later: see `rows`.
    ///
    /// The authority's half uses this when it deletes a space, with a
    /// `may_delete` that says yes, after it has taken its policy away.
    pub(super) fn clear_in(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
        space: SpaceRef<'_>,
        may_delete: &dyn Fn(Nsid<'_>) -> bool,
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        let Some(had) = self.repo_row(tx, account, space)? else {
            return Ok(None);
        };
        let own = space.authority().as_str() == account.did
            && self
                .hosted_space(space)?
                .is_some_and(|hosted| hosted.policy().is_some());
        let mut keep: Vec<String> = Vec::new();
        let mut any = false;
        let mut from = String::new();
        // One step down the index for each collection there is.
        while let Some(path) = tx
            .prepare_cached(
                "SELECT path FROM space_record WHERE repo = ?1 AND path >= ?2 ORDER BY path LIMIT 1",
            )?
            .query_row((had.rows, &from), |row| row.get::<_, String>(0))
            .optional()?
        {
            let path = RepoPath::new(&path).map_err(|_| Error::Corrupt("a stored path"))?;
            let collection = Nsid::new(path.collection())
                .map_err(|_| Error::Corrupt("a stored path's collection"))?;
            if own && reserved(collection) {
                keep.push(collection.as_str().to_owned());
            } else if may_delete(collection) {
                any = true;
            } else {
                return Err(SpaceError::NotAllowed(collection.as_str().to_owned()));
            }
            from = after_collection(collection.as_str());
        }
        if !any {
            return Ok(None);
        }

        let rows = rows::begin(tx, account.id, now_micros)?;
        let mut hash = SetHash::empty();
        for collection in &keep {
            let mut stmt = tx.prepare_cached(
                "SELECT path, cid, bytes FROM space_record
                 WHERE repo = ?1 AND path >= ?2 AND path < ?3 ORDER BY path",
            )?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO space_record (repo, path, cid, bytes) VALUES (?1, ?2, ?3, ?4)",
            )?;
            let mut found = stmt.query((
                had.rows,
                format!("{collection}/"),
                after_collection(collection),
            ))?;
            while let Some(row) = found.next()? {
                let path: String = row.get(0)?;
                let cid = cid_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?;
                let bytes = row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
                hash.add(&path, &cid).map_err(too_long)?;
                insert.execute((rows, &path, cid.as_bytes().as_slice(), bytes))?;
            }
        }
        keep_state(tx, rows, &hash)?;
        rows::take(tx, account.id, Some(had.rows), rows)?;
        let (rev, rev_number) = next_rev(Some(had.rev), now_micros)?;
        let data = hash.data();
        let head = Head {
            rev: rev_number,
            data,
            ops: 0,
            floor: Some(rev_number),
        };
        self.move_head(tx, &had, rows, &head)?;
        Ok(Some(SpaceCommitted {
            repo: had.id,
            rev,
            data,
            cids: Vec::new(),
            step: None,
            told: false,
            first: false,
        }))
    }

    /// What the store has of the account's repo in a space.
    fn repo_row(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<Option<Row>, Error> {
        let mut stmt = tx.prepare_cached(
            "SELECT r.id, r.rows, r.rev, r.data, r.ops, r.floor, r.told
             FROM space s JOIN space_repo r ON r.space = s.id AND r.account = ?1
             WHERE s.uri = ?2",
        )?;
        let mut found = stmt.query((account.id, space.as_str()))?;
        let Some(row) = found.next()? else {
            return Ok(None);
        };
        Ok(Some(Row {
            id: row.get(0)?,
            rows: row.get(1)?,
            rev: row.get(2)?,
            data: digest_column(row.get_ref(3)?.as_blob().map_err(rusqlite::Error::from)?)?,
            ops: row.get(4)?,
            floor: row.get(5)?,
            told: row.get(6)?,
        }))
    }

    /// Makes the account a repo in a space, with nothing in it yet. Its
    /// revision is 0, which is before any other, until the commit it is made
    /// for gives it one.
    fn new_repo(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<Row, SpaceError> {
        if !self.judged_here(tx, space)? {
            self.room_for_unheard(tx, account)?;
        }
        let space = space_number(tx, space)?;
        let rows = rows::begin(tx, account.id, 0)?;
        rows::take(tx, account.id, None, rows)?;
        let data = empty_data();
        tx.prepare_cached(
            "INSERT INTO space_repo (space, account, rows, rev, data, ops)
             VALUES (?1, ?2, ?3, 0, ?4, 0)",
        )?
        .execute((space, account.id, rows, data.as_slice()))?;
        Ok(Row {
            id: tx.last_insert_rowid(),
            rows,
            rev: 0,
            data,
            ops: 0,
            floor: None,
            told: None,
        })
    }

    /// Refuses one more repo in a space elsewhere if the account has
    /// [`MAX_UNHEARD`] whose hosts have never taken word of them.
    pub(super) fn room_for_unheard(
        &self,
        tx: &Transaction<'_>,
        account: &Account,
    ) -> Result<(), SpaceError> {
        let unheard: i64 = tx
            .prepare_cached("SELECT count(*) FROM space_repo WHERE account = ?1 AND told IS NULL")?
            .query_row([account.id], |row| row.get(0))?;
        if unheard >= MAX_UNHEARD {
            return Err(SpaceError::TooMany(Bound::Unheard));
        }
        Ok(())
    }

    /// Gives a repo a new head. What its host was last told goes with it, and
    /// a host that had been given up on is tried once more. An archive the repo
    /// came from is now behind it.
    fn move_head(
        &self,
        tx: &Transaction<'_>,
        had: &Row,
        rows: i64,
        head: &Head,
    ) -> Result<(), Error> {
        tx.prepare_cached(
            "UPDATE space_repo SET rows = ?2, rev = ?3, data = ?4, ops = ?5, floor = ?6,
                told = ?7, tries = min(tries, ?8), source_rev = NULL, source_data = NULL
             WHERE id = ?1",
        )?
        .execute((
            had.id,
            rows,
            head.rev,
            head.data.as_slice(),
            head.ops,
            head.floor,
            self.told.of(had.id, had.told),
            super::told::GIVE_UP_TRIES - 1,
        ))?;
        Ok(())
    }

    /// The account's repo in a space as it stands, if it has one.
    ///
    /// It has none in a space of its own that it has deleted. The row stays,
    /// so that the revisions do not go back if the space is made again, but
    /// whoever asks is not shown an empty repo in a space that is gone.
    ///
    /// Reads that must agree with it, as the records of a page with its
    /// revision, are made inside one [`Store::snapshot`] with this.
    pub fn space_head(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<Option<SpaceHead>, Error> {
        if !schema::present(&self.conn)? {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id, r.id, r.rows, r.floor, r.rev, r.data
             FROM space s JOIN space_repo r ON r.space = s.id AND r.account = ?1
             WHERE s.uri = ?2 AND (s.policy IS NOT NULL OR s.host IS NOT r.account)",
        )?;
        let mut found = stmt.query((account.id, space.as_str()))?;
        let Some(row) = found.next()? else {
            return Ok(None);
        };
        Ok(Some(SpaceHead {
            space: row.get(0)?,
            repo: row.get(1)?,
            rows: row.get(2)?,
            floor: row.get::<_, Option<i64>>(3)?.map(rev_column).transpose()?,
            rev: rev_column(row.get(4)?)?,
            data: digest_column(row.get_ref(5)?.as_blob().map_err(rusqlite::Error::from)?)?,
        }))
    }

    /// One record of a repo in a space.
    pub fn space_record(
        &self,
        head: &SpaceHead,
        path: RepoPath<'_>,
    ) -> Result<Option<Record>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT cid, bytes FROM space_record WHERE repo = ?1 AND path = ?2")?;
        let mut found = stmt.query((head.rows, path.as_str()))?;
        let Some(row) = found.next()? else {
            return Ok(None);
        };
        Ok(Some(Record {
            cid: cid_column(row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?)?,
            bytes: row.get(1)?,
        }))
    }

    /// The time in the newest revision of any space or any repo in one, in
    /// microseconds: a clock that stands before it is wrong.
    pub fn space_newest_micros(&self) -> Result<Option<u64>, Error> {
        if !schema::present(&self.conn)? {
            return Ok(None);
        }
        let newest: Option<i64> = self.conn.query_row(
            "SELECT max(rev) FROM (SELECT max(rev) AS rev FROM space_repo
                                   UNION ALL SELECT max(rev) FROM space)",
            [],
            |row| row.get(0),
        )?;
        newest
            .map(|rev| Ok(rev_column(rev)?.timestamp_micros()))
            .transpose()
    }
}

/// The record at a path: its row, and its CID.
fn record_at(tx: &Transaction<'_>, rows: i64, path: &str) -> Result<Option<(i64, Cid)>, Error> {
    let mut stmt =
        tx.prepare_cached("SELECT id, cid FROM space_record WHERE repo = ?1 AND path = ?2")?;
    let mut found = stmt.query((rows, path))?;
    let Some(row) = found.next()? else {
        return Ok(None);
    };
    let cid = cid_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?;
    Ok(Some((row.get(0)?, cid)))
}

/// The revision of a repo after this one, as it is given out and as it is kept.
pub(super) fn next_rev(prev: Option<i64>, now_micros: u64) -> Result<(Tid, i64), SpaceError> {
    next_tid(prev, now_micros, CLOCK_ID)
}

/// The same with a clock identifier.
pub(super) fn next_tid(
    prev: Option<i64>,
    now_micros: u64,
    clock_id: u16,
) -> Result<(Tid, i64), SpaceError> {
    let prev = prev.filter(|rev| *rev != 0).map(rev_column).transpose()?;
    let rev = Tid::next(prev, now_micros, clock_id).ok_or(WriteError::Clock)?;
    let number = rev_value(rev).ok_or(WriteError::Clock)?;
    Ok((rev, number))
}
