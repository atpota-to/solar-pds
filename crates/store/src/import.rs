//! Taking in a whole repo from a CAR file.

use crate::door::DoorId;
use crate::operation::Before;
use crate::{Account, Error, ImportError, Store, rev_value, session};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_drisl::{Cid, Codec};
use solarpds_mst::{BlockStore, Error as TreeError, Visit, WalkOptions, walk};
use solarpds_repo::{
    CarItem, CarStream, CarStreamError, Commit, CommitError, PublicKey, record_type,
};
use solarpds_syntax::RepoPath;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The largest block an import accepts, in bytes. The atproto guidance is a
/// megabyte for a record; tree nodes and commits are far smaller.
pub const MAX_BLOCK_LEN: usize = 2 * 1024 * 1024;

/// How much an import may store beyond twice what it was sent, in bytes. See
/// [`ImportError::TooMuchRepetition`].
pub(crate) const REPETITION_SLACK: u64 = 1024 * 1024;

/// How an import should be checked.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions<'a> {
    /// The account the repo must belong to, if the caller knows.
    pub expect_did: Option<&'a str>,
    /// The key the commit must be signed with, if the caller has it. It
    /// should come from the account's DID document.
    pub key: Option<&'a PublicKey>,
    /// Other keys that it may be signed with as well: those that the account had
    /// before. A server that takes a repo in need not sign it, so until the
    /// account writes something its commit is as the server before signed it.
    pub keys_before: &'a [PublicKey],
    /// The latest revision time to accept, in microseconds since the Unix
    /// epoch: the caller's clock plus whatever leeway it allows. A repo whose
    /// revision is later than this is refused.
    pub latest_rev_micros: Option<u64>,
    /// Whether the account comes in deactivated, as one being moved in
    /// does until it is ready: see [`Store::activate`](crate::Store::activate).
    pub deactivated: bool,
}

/// What an import took in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    /// The account as it now stands in the store.
    pub account: Account,
    /// Tree nodes stored.
    pub nodes: u64,
    /// Records stored, counting a record once for each path it sits at.
    pub records: u64,
    /// Records that were here and are not in what came, or not like this: they are gone.
    pub gone: u64,
    /// Records that have no `$type` field. They are stored like any other.
    pub records_without_type: u64,
    /// Distinct blocks the file held.
    pub blocks_received: u64,
    /// Blocks that were in the file but are not part of the repo, and were
    /// dropped. This is a lower bound: a record that sits at several paths is
    /// one block but counts as several records, which hides that many strays.
    pub unused_blocks: u64,
}

/// The start of the name of every scratch file belonging to a store. What may follow is
/// in [`is_scratch`].
pub(crate) fn staging_prefix(store: &Path) -> Option<String> {
    Some(format!("{}.import", store.file_name()?.to_str()?))
}

/// Whether a file has one of the names that scratch files are made by: the process and
/// a count, as [`scratch_path`] makes them, 16 digits, as [`Store::scratch`] does, or
/// nothing more, as the first versions did. Anything else that begins as they do is
/// somebody's own, such as a copy that they have called `store.db.import-2026-12-24.car`.
fn is_scratch(name: &str, prefix: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix('-') else {
        return rest.is_empty();
    };
    let count = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match rest.split_once('-') {
        Some((process, n)) => count(process) && count(n),
        None => rest.len() == 16 && rest.bytes().all(|b| b.is_ascii_hexdigit()),
    }
}

/// Removes scratch files that imports into this store left behind.
///
/// An import removes its own scratch file when it ends, however it ends, so
/// one that is still there was orphaned by a crash or a power cut. If another
/// process is importing into the same store at this moment, its scratch file
/// is removed too. On Unix that does it no harm: an open file stays usable
/// after its name is gone.
pub(crate) fn clear_stale(store: &Path) {
    let (Some(dir), Some(prefix)) = (store.parent(), staging_prefix(store)) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| is_scratch(name, &prefix))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A name beside a store for the scratch database of an import, which needs one
/// for as long as it is there: what [`staging_prefix`] says, and what is there by
/// it is nothing anyone needs. A file that needs none is [`Store::scratch`]'s.
fn scratch_path(store: &Path) -> Result<PathBuf, Error> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "{}-{}-{}",
        staging_prefix(store).ok_or(Error::Path)?,
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let path = store.with_file_name(name);
    let _ = std::fs::remove_file(&path);
    Ok(path)
}

/// Makes a file that is not there yet and that nobody else may read.
fn private(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

impl Store {
    /// A new file beside the store, for something large on its way in or out. It
    /// can be read and written, and has no name by the time it is given out: what
    /// is in it is gone once it is closed, however that comes about, and nothing
    /// else can open it.
    ///
    /// It is on the disk the store is on, which is where there is room for what
    /// the store takes in, if there is any. Where a system keeps temporary files
    /// may be its memory.
    pub fn scratch(&self) -> Result<File, Error> {
        let prefix = staging_prefix(&self.path).ok_or(Error::Path)?;
        loop {
            // If this is cut short before the name is gone, the next opening of
            // the store clears away what has it.
            let name = u64::from_le_bytes(session::random::<8>()?);
            let path = self.path.with_file_name(format!("{prefix}-{name:016x}"));
            let file = match private(&path) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                other => other?,
            };
            return match std::fs::remove_file(&path) {
                // Another process has just opened the store.
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
                _ => Ok(file),
            };
        }
    }
}

/// A scratch database attached for the length of one import, and removed
/// afterwards whatever happens.
///
/// Blocks arrive in any order, and nothing says which are tree nodes and
/// which are records until the tree has been walked from the commit. So
/// they are parked here first. It is a file, so parking a large repo costs
/// disk and not memory, and it has no journal, so parking is cheap.
pub(crate) struct Staging<'c> {
    pub(crate) conn: &'c Connection,
    path: PathBuf,
}

impl<'c> Staging<'c> {
    pub(crate) fn attach(
        conn: &'c Connection,
        store: &Path,
        cache_kib: u32,
        tables: &str,
    ) -> Result<Self, Error> {
        // A name of its own, so two imports never share a scratch file.
        let path = scratch_path(store)?;
        // The store's path was made absolute and checked to be UTF-8 when it
        // was opened, so this is too, and SQLite reads it as a plain path.
        let text = path.to_str().ok_or(Error::Path)?;
        // It is made here, for this account alone: SQLite makes none for a connection to
        // a store that had to be there already.
        private(&path)?;
        if let Err(e) = conn.execute("ATTACH DATABASE ?1 AS staging", [text]) {
            let _ = std::fs::remove_file(&path);
            return Err(e.into());
        }
        let staging = Staging { conn, path };
        conn.pragma_update(Some("staging"), "synchronous", "OFF")?;
        conn.pragma_update(Some("staging"), "cache_size", -i64::from(cache_kib))?;
        // Without a journal, tables that are half made where the disk is full could not
        // be taken back, and nothing could be done over this connection any more.
        conn.pragma_update(Some("staging"), "journal_mode", "MEMORY")?;
        conn.execute_batch(&format!(
            "BEGIN;
             CREATE TABLE staging.block (cid BLOB PRIMARY KEY, bytes BLOB NOT NULL)
             STRICT, WITHOUT ROWID;
             {tables}
             COMMIT"
        ))
        .inspect_err(|_| {
            let _ = conn.execute_batch("ROLLBACK");
        })?;
        conn.pragma_update(Some("staging"), "journal_mode", "OFF")?;
        Ok(staging)
    }
}

impl Drop for Staging<'_> {
    fn drop(&mut self) {
        let _ = self.conn.execute_batch("DETACH DATABASE staging");
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The parked blocks, as something the tree walker can read from.
pub(crate) struct Parked<'c> {
    stmt: rusqlite::Statement<'c>,
}

impl<'c> Parked<'c> {
    /// Reads from the blocks that are parked beside this connection's store.
    pub(crate) fn new(conn: &'c Connection) -> Result<Self, rusqlite::Error> {
        Ok(Parked {
            stmt: conn.prepare(SELECT_PARKED)?,
        })
    }
}

impl BlockStore for Parked<'_> {
    type Error = rusqlite::Error;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, rusqlite::Error> {
        buf.clear();
        let mut rows = self.stmt.query([cid.as_bytes().as_slice()])?;
        match rows.next()? {
            Some(row) => {
                buf.extend_from_slice(row.get_ref(0)?.as_blob()?);
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

/// What a repo that comes is made of, by the blocks that are parked: worked out before the
/// store is written to, so that nobody else has to wait for that.
const SORTED: &str = "
    CREATE TABLE staging.node (cid BLOB PRIMARY KEY) STRICT, WITHOUT ROWID;
    CREATE TABLE staging.record (
        collection TEXT NOT NULL, rkey TEXT NOT NULL, cid BLOB NOT NULL,
        PRIMARY KEY (collection, rkey)) STRICT, WITHOUT ROWID;
    CREATE TABLE staging.reference (
        cid BLOB NOT NULL, collection TEXT NOT NULL, rkey TEXT NOT NULL,
        mime TEXT NOT NULL, size INTEGER,
        PRIMARY KEY (cid, collection, rkey)) STRICT, WITHOUT ROWID;";

const SELECT_PARKED: &str = "SELECT bytes FROM staging.block WHERE cid = ?1";

impl Store {
    /// Reads a repo export from `input` and stores it as a new account.
    ///
    /// Everything is checked before anything is kept: each block against its
    /// hash, the commit, the tree's whole structure, every path, and every
    /// record. If any check fails the store is left exactly as it was.
    ///
    /// A record must be canonical DRISL, without floats, and a map. It need
    /// not have a `$type`: real repos hold records without one.
    ///
    /// Blocks in the file that are not part of the repo are dropped.
    ///
    /// Memory use does not depend on the size of the repo: the input is read
    /// in pieces, blocks wait on disk, and the tree is walked one path at a
    /// time. Disk use is bounded by the input too: see
    /// [`ImportError::TooMuchRepetition`].
    pub fn import_repo(
        &mut self,
        input: &mut dyn Read,
        options: &ImportOptions<'_>,
    ) -> Result<ImportReport, ImportError> {
        self.take_one_in(input, options, Instead::Never)
    }

    /// Takes in a repo, as [`Store::import_repo`] does, in place of the repo
    /// of an account that is here and deactivated, as one moved away leaves
    /// it, so that it can be moved back. Its tree and records are replaced;
    /// its keys, passwords, the apps signed in to it, preferences and blobs
    /// stay, and it stays deactivated. An account not here is made, as by
    /// `import_repo`; one here and active is refused with
    /// [`ImportError::AccountExists`]. So is one of which an operation is on its way
    /// ([`Error::OnItsWay`]), or that takes no writes ([`Error::NoWrites`]).
    pub fn replace_repo(
        &mut self,
        input: &mut dyn Read,
        options: &ImportOptions<'_>,
    ) -> Result<ImportReport, ImportError> {
        self.take_one_in(input, options, Instead::Always)
    }

    /// The same for a repo that a tool brings through the door in with this id. It is taken in
    /// only if that door is open still as it takes the place of the one here
    /// ([`Error::NoDoor`]).
    ///
    /// Nobody has compared the two. So it is refused with [`ImportError::OnlyHere`] if the
    /// repo here has a record which the one that comes has not, or has otherwise, unless the
    /// door is one that replaces posts. A repo that an earlier import kept is not compared
    /// with a later one of the same account: nobody writes to one that is not active, so
    /// there is nothing in it but what came from there. Nor is one that `move-out` took, whole
    /// and as it is here, to the server that the DID names, where this one comes from: what is
    /// missing was deleted there, unless that server lost it. If the DID names the account here,
    /// as where this store was put back to a copy, that may have been any server. How much
    /// is missing says [`ImportReport::gone`].
    pub fn bring_repo(
        &mut self,
        input: &mut dyn Read,
        options: &ImportOptions<'_>,
        door: &DoorId,
        now_micros: u64,
    ) -> Result<ImportReport, ImportError> {
        self.take_one_in(input, options, Instead::ByDoor(door, now_micros))
    }

    /// All three of them. What is left of an account that was deleted here goes first, since
    /// the same DID may have it again.
    fn take_one_in(
        &mut self,
        input: &mut dyn Read,
        options: &ImportOptions<'_>,
        instead: Instead<'_>,
    ) -> Result<ImportReport, ImportError> {
        self.clear_deleted()?;
        let staging = Staging::attach(&self.conn, &self.path, self.cache_kib, SORTED)?;
        let result = import(&self.conn, input, options, instead);
        drop(staging);
        result
    }
}

/// Whether a repo may take the place of one that is here.
#[derive(Clone, Copy)]
enum Instead<'a> {
    Never,
    Always,
    /// If this door is open at this time, and as its owner said.
    ByDoor(&'a DoorId, u64),
}

/// What parking found.
pub(crate) struct ParkedInput {
    /// The first root in the header.
    pub(crate) root: Cid,
    /// Distinct blocks parked.
    pub(crate) blocks: u64,
    /// Their bytes, added up.
    pub(crate) bytes: u64,
}

/// Where an import parks its blocks.
pub(crate) const PARK: &str = "INSERT OR IGNORE INTO staging.block (cid, bytes) VALUES (?1, ?2)";

/// Parks every block of the input with this statement, which is given its CID and its
/// bytes, checking each against its hash.
pub(crate) fn park(
    conn: &Connection,
    input: &mut dyn Read,
    insert: &str,
) -> Result<ParkedInput, ImportError> {
    let tx = conn.unchecked_transaction()?;
    let mut root: Option<Cid> = None;
    let (mut blocks, mut bytes) = (0u64, 0u64);
    {
        let mut insert = tx.prepare(insert)?;
        let mut stream = CarStream::new(MAX_BLOCK_LEN + Cid::LEN);
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = match input.read(&mut chunk) {
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            let Some(piece) = chunk.get(..n).filter(|p| !p.is_empty()) else {
                break;
            };
            let pushed = stream.push(piece, |item| -> Result<(), ImportError> {
                match item {
                    CarItem::Header { roots } => root = roots.first().copied(),
                    CarItem::Block { cid, data } => {
                        if !cid.matches(data) {
                            return Err(ImportError::HashMismatch(cid));
                        }
                        // A block that appears twice is kept once.
                        if insert.execute((cid.as_bytes().as_slice(), data))? > 0 {
                            blocks += 1;
                            bytes += data.len() as u64;
                        }
                    }
                }
                Ok(())
            });
            match pushed {
                Ok(()) => {}
                Err(CarStreamError::Car(e)) => return Err(ImportError::Car(e)),
                Err(CarStreamError::Handler(e)) => return Err(e),
            }
        }
        stream.finish().map_err(ImportError::Car)?;
    }
    tx.commit()?;
    Ok(ParkedInput {
        root: root.ok_or(ImportError::NoRoot)?,
        blocks,
        bytes,
    })
}

/// How many records an account has here that are not among those that came, or are there
/// otherwise, and the path of one of them.
fn goes(tx: &Transaction<'_>, account: i64) -> Result<(u64, Option<String>), Error> {
    let (count, path): (i64, _) = tx.query_row(
        "SELECT count(*), min(r.collection || '/' || r.rkey) FROM record r
         WHERE r.account = ?1
           AND NOT EXISTS (SELECT 1 FROM staging.record n WHERE n.collection = r.collection
                               AND n.rkey = r.rkey AND n.cid = r.cid)",
        [account],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok((count.unsigned_abs(), path))
}

/// Whether what is here and does not come is known to have been deleted elsewhere: what comes is
/// no older, and an earlier import kept what is here, or the server that the DID names had all
/// of it too.
///
/// A DID that names this very server has come home already, and what is here is a copy from
/// before that. Any server may have had all of it then: whoever made that move was asked, but
/// for the one who went past a refusal, which `docs/identity.md` tells of.
fn is_known_there(tx: &Transaction<'_>, account: i64, did: &str, rev: i64) -> Result<bool, Error> {
    let known = crate::chain::known(tx, did)?;
    let kept = known.import.as_ref().map(|cid| cid.as_bytes().as_slice());
    let sql = "SELECT 1 FROM account WHERE id = ?1 AND commit_cid IS ?2 AND rev <= ?3";
    let mut is_kept = tx.prepare_cached(sql)?;
    let chain = known.chain.as_ref();
    let named = chain.and_then(|chain| chain.signing_key());
    let is_home = named.is_some() && named == Before::read(tx, did)?.signing_key().as_deref();
    let server = chain.and_then(|chain| chain.server());
    Ok(is_kept.exists((account, kept, rev))?
        || crate::elsewhere::had_all(tx, account, server, is_home, rev)?)
}

fn import(
    conn: &Connection,
    input: &mut dyn Read,
    options: &ImportOptions<'_>,
    instead: Instead<'_>,
) -> Result<ImportReport, ImportError> {
    let parked = park(conn, input, PARK)?;
    let root = parked.root;

    // The commit.
    if root.codec() != Codec::Drisl {
        return Err(ImportError::Commit(CommitError::LinkCodec));
    }
    let mut scratch = Vec::new();
    let mut lookup = Parked::new(conn)?;
    if !lookup.get(&root, &mut scratch)? {
        return Err(ImportError::MissingCommit(root));
    }
    let commit = Commit::decode(&scratch).map_err(ImportError::Commit)?;
    if options.expect_did.is_some_and(|did| did != commit.did) {
        return Err(ImportError::WrongDid { found: commit.did });
    }
    if let Some(key) = options.key
        && commit.verify(key).is_err()
        && !options
            .keys_before
            .iter()
            .any(|key| commit.verify(key).is_ok())
    {
        return Err(ImportError::BadSignature);
    }
    let rev = rev_value(commit.rev).ok_or(ImportError::RevOutOfRange)?;
    if options
        .latest_rev_micros
        .is_some_and(|latest| commit.rev.timestamp_micros() > latest)
    {
        return Err(ImportError::RevOutOfRange);
    }

    let sorting = conn.unchecked_transaction()?;
    // Records are stored once per path, each with its whole name, of which a node has
    // only what the one before it does not begin with. A file that names one large
    // record at thousands of paths would otherwise turn a megabyte into gigabytes, so
    // what is stored may not pass twice what was sent.
    let allowance = parked
        .bytes
        .saturating_mul(2)
        .saturating_add(REPETITION_SLACK);
    let (mut nodes, mut records, mut untyped, mut stored) = (0u64, 0u64, 0u64, 0u64);
    let mut failure: Option<ImportError> = None;
    let mut record = Vec::new();
    {
        let mut tree = Parked::new(conn)?;
        let mut put_node = conn.prepare("INSERT INTO staging.node (cid) VALUES (?1)")?;
        let mut put_record =
            conn.prepare("INSERT INTO staging.record (collection, rkey, cid) VALUES (?1, ?2, ?3)")?;
        let mut put_reference = conn.prepare(
            "INSERT OR IGNORE INTO staging.reference (cid, collection, rkey, mime, size)
             VALUES (?2, ?3, ?4, ?5, ?6)",
        )?;
        // Each block was checked against its hash when it was parked.
        let options = WalkOptions {
            check_hashes: false,
        };
        let walked = walk(&mut tree, &commit.data, options, |visit| {
            let step = (|| -> Result<(), ImportError> {
                match visit {
                    Visit::Node { cid, bytes, .. } => {
                        put_node.execute([cid.as_bytes().as_slice()])?;
                        nodes += 1;
                        stored += bytes.len() as u64;
                    }
                    Visit::Leaf { key, value } => {
                        let path = core::str::from_utf8(key)
                            .ok()
                            .and_then(|p| RepoPath::new(p).ok())
                            .ok_or_else(|| {
                                ImportError::InvalidPath(String::from_utf8_lossy(key).into_owned())
                            })?;
                        if !lookup.get(value, &mut record)? {
                            return Err(ImportError::MissingRecord {
                                path: path.as_str().to_owned(),
                                cid: *value,
                            });
                        }
                        let kind = record_type(&record).map_err(|error| ImportError::Record {
                            path: path.as_str().to_owned(),
                            error,
                        })?;
                        if kind.is_none() {
                            untyped += 1;
                        }
                        put_record.execute((
                            path.collection(),
                            path.rkey(),
                            value.as_bytes().as_slice(),
                        ))?;
                        stored += crate::blob::note_references(
                            &mut put_reference,
                            0,
                            path.collection(),
                            path.rkey(),
                            &record,
                        )?;
                        records += 1;
                        stored += (record.len() + key.len()) as u64;
                    }
                }
                if stored > allowance {
                    return Err(ImportError::TooMuchRepetition);
                }
                Ok(())
            })();
            match step {
                Ok(()) => true,
                Err(e) => {
                    failure = Some(e);
                    false
                }
            }
        });
        if let Some(e) = failure {
            return Err(e);
        }
        match walked {
            Ok(()) => {}
            // The scratch database failing is the store failing, not the
            // repo being wrong.
            Err(TreeError::Store(e)) => return Err(e.into()),
            Err(e) => return Err(ImportError::Tree(e.to_string())),
        }
    }
    drop(lookup);
    sorting.commit()?;

    // From here on, one transaction: all of the repo or none of it. It takes
    // the write lock at the start, so that if another writer holds it this
    // waits its turn, where a transaction that began by reading would fail
    // the moment it tried to write.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    crate::power::open_for_writes(&tx)?;
    let existing: Option<(i64, Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT id, status, handle FROM account WHERE did = ?1 AND status IS NOT 'deleted'",
            [&commit.did],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let mut gone = None;
    let (account, handle) = match existing {
        // Its account was made at the door, with keys. One without any is no use to it.
        None if matches!(instead, Instead::ByDoor(..)) => {
            return Err(Error::NoSuchAccount.into());
        }
        None => {
            crate::begun::refuse(&tx, &commit.did)?;
            let id = crate::write::put_account(
                &tx,
                &commit.did,
                (&root, &scratch),
                rev,
                &commit.data,
                None,
                !options.deactivated,
            )?;
            (id, None)
        }
        // The repo goes, and the new one takes its place; the account and
        // what is kept beside the repo stay.
        Some((id, Some(_), handle)) if !matches!(instead, Instead::Never) => {
            crate::operation::refuse(&tx, &commit.did)?;
            crate::still::takes_writes(&tx, &commit.did, None)?;
            let (records, path) = goes(&tx, id)?;
            if let Instead::ByDoor(door, now_micros) = instead {
                let there = crate::door::open(&tx, &commit.did, now_micros)?;
                let there = there.filter(|it| it.id == *door && !it.is_out());
                if !there.ok_or(Error::NoDoor)?.terms.replace_posts
                    && let Some(path) = path
                    && !is_known_there(&tx, id, &commit.did, rev)?
                {
                    return Err(ImportError::OnlyHere { path, records });
                }
            }
            gone = Some(records);
            for table in ["node", "record", "record_blob"] {
                tx.execute(&format!("DELETE FROM {table} WHERE account = ?1"), [id])?;
            }
            tx.execute(
                "UPDATE account SET commit_cid = ?2, commit_bytes = ?3, rev = ?4, data_cid = ?5
                 WHERE id = ?1",
                (
                    id,
                    root.as_bytes().as_slice(),
                    &scratch,
                    rev,
                    commit.data.as_bytes().as_slice(),
                ),
            )?;
            (id, handle)
        }
        Some(_) => return Err(ImportError::AccountExists(commit.did)),
    };

    // In the order of each table's key, which is quickest, and is all that others wait for.
    // Each statement is given both numbers, and the last has no use for the second.
    for sql in [
        "INSERT INTO node (account, cid, bytes, rev)
         SELECT ?1, n.cid, b.bytes, ?2 FROM staging.node n CROSS JOIN staging.block b
             ON b.cid = n.cid ORDER BY n.cid",
        "INSERT INTO record (account, collection, rkey, cid, bytes, rev)
         SELECT ?1, r.collection, r.rkey, r.cid, b.bytes, ?2
         FROM staging.record r CROSS JOIN staging.block b ON b.cid = r.cid
         ORDER BY r.collection, r.rkey",
        "INSERT INTO record_blob (account, cid, collection, rkey, mime, size)
         SELECT ?1, cid, collection, rkey, mime, size FROM staging.reference
         WHERE ?2 IS NOT NULL ORDER BY cid, collection, rkey",
    ] {
        tx.execute(sql, (account, rev))?;
    }
    if gone.is_some() {
        crate::elsewhere::taken_in(&tx, account, &root, commit.rev)?;
    }
    crate::chain::imported(&tx, &commit.did, &root)?;
    // Nothing after this line can fail the import: once the transaction is
    // committed the repo is in, and the caller must be told so.
    tx.commit()?;

    Ok(ImportReport {
        account: Account {
            id: account,
            did: commit.did,
            commit: root,
            rev: commit.rev,
            data: commit.data,
            handle,
        },
        nodes,
        records,
        gone: gone.unwrap_or_default(),
        records_without_type: untyped,
        blocks_received: parked.blocks,
        unused_blocks: parked.blocks.saturating_sub(1 + nodes + records),
    })
}
