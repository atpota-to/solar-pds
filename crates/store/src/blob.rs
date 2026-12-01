//! Blobs: the images and videos records refer to.
//!
//! A blob's bytes are a file, `<store>.blobs/<did>/<cid>`, beside the store,
//! so that a backup is still a copy of files. The store keeps two tables: the
//! blobs that are here, and which records refer to which blobs. A blob can be
//! referred to and not be here: an imported repo brings its records and not
//! its blobs, which come afterwards.

use crate::{Account, Error, Store, rev_value};
use rusqlite::{Connection, OptionalExtension, Statement};
use solarpds_drisl::{Cid, CidHasher, Codec};
use solarpds_repo::blob_refs;
use solarpds_syntax::Tid;
use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The largest blob that is taken in, in bytes. The reference PDS allows
/// videos of 100 MB.
pub const MAX_BLOB_LEN: u64 = 128 * 1024 * 1024;

/// A blob that is here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobInfo {
    /// Its CID.
    pub cid: Cid,
    /// Its MIME type, as the record that refers to it gives it.
    pub mime: String,
    /// Its size in bytes.
    pub size: u64,
    /// Where its bytes are.
    pub path: PathBuf,
}

/// What came of adding a blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobAdded {
    /// It was not here, and now is.
    Added(BlobInfo),
    /// It was here already.
    AlreadyHere(BlobInfo),
}

/// Why a blob was not added.
#[derive(Debug)]
pub enum BlobError {
    /// The store failed, or the file could not be written.
    Store(Error),
    /// No record in the account refers to a blob with these bytes.
    NotReferenced(Cid),
    /// A record gives the blob a different size from the bytes offered.
    WrongSize {
        /// The blob's CID.
        cid: Cid,
        /// The size the record gives.
        expected: i64,
        /// The size of what was offered.
        found: u64,
    },
    /// The blob is larger than [`MAX_BLOB_LEN`].
    TooLarge,
}

impl fmt::Display for BlobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlobError::Store(e) => write!(f, "{e}"),
            BlobError::NotReferenced(cid) => {
                write!(f, "no record in the repo refers to {cid}")
            }
            BlobError::WrongSize {
                cid,
                expected,
                found,
            } => write!(
                f,
                "a record gives {cid} a size of {expected} bytes, and the file is {found}"
            ),
            BlobError::TooLarge => write!(f, "larger than {MAX_BLOB_LEN} bytes"),
        }
    }
}

impl std::error::Error for BlobError {}

impl<E: Into<Error>> From<E> for BlobError {
    fn from(e: E) -> Self {
        BlobError::Store(e.into())
    }
}

/// The statement that records one reference.
pub(crate) const INSERT_REFERENCE: &str = "INSERT OR IGNORE INTO record_blob
    (account, cid, collection, rkey, mime, size) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";

/// Records which blobs one record refers to. A record that cannot be read
/// refers to nothing: it was already accepted as a record, and is not
/// refused now.
///
/// Returns about how many bytes the rows take, the index on them included,
/// so that an import can count them against what it may store.
pub(crate) fn note_references(
    insert: &mut Statement<'_>,
    account: i64,
    collection: &str,
    rkey: &str,
    record: &[u8],
) -> Result<u64, rusqlite::Error> {
    let mut bytes = 0u64;
    for found in blob_refs(record).unwrap_or_default() {
        insert.execute((
            account,
            found.cid.as_bytes().as_slice(),
            collection,
            rkey,
            &found.mime,
            found.size,
        ))?;
        // The row, and the index entry that repeats the collection and
        // record key.
        let place = (collection.len() + rkey.len()) as u64;
        bytes += (Cid::LEN + found.mime.len() + 16) as u64 + 2 * place;
    }
    Ok(bytes)
}

/// The migration's own step: finds the references in every record already
/// stored.
pub(crate) fn find_references(conn: &Connection) -> Result<(), Error> {
    let mut insert = conn.prepare(INSERT_REFERENCE)?;
    let mut select = conn.prepare("SELECT account, collection, rkey, bytes FROM record")?;
    let mut rows = select.query([])?;
    while let Some(row) = rows.next()? {
        let account: i64 = row.get(0)?;
        let collection = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
        let rkey = row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?;
        let bytes = row.get_ref(3)?.as_blob().map_err(rusqlite::Error::from)?;
        note_references(&mut insert, account, collection, rkey, bytes)?;
    }
    Ok(())
}

/// Removes scratch files that blobs being taken in left behind, in every
/// account's blob directory. Taking a blob in removes its own scratch file
/// however it ends, unless the process itself is stopped, so one still there
/// was left by a crash, a kill or a power cut. As with an import's scratch
/// file, one belonging to another process doing this at this moment is
/// removed too, and on Unix its open file stays usable.
pub(crate) fn clear_stale(root: &Path) {
    let Ok(accounts) = fs::read_dir(root) else {
        return;
    };
    for account in accounts.flatten() {
        let Ok(files) = fs::read_dir(account.path()) else {
            continue;
        };
        for file in files.flatten() {
            if file
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(".incoming-"))
            {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

/// Removes a file when dropped, unless told to keep it.
struct Scratch {
    path: PathBuf,
    keep: bool,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Whether the file at `path` is `size` bytes that hash to `cid`. It is read
/// a piece at a time.
fn file_holds(path: &Path, cid: &Cid, size: u64) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    if file.metadata().map(|m| m.len()).ok() != Some(size) {
        return false;
    }
    let mut hasher = CidHasher::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => hasher.update(chunk.get(..n).unwrap_or_default()),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    hasher.finish(Codec::Raw) == *cid
}

/// Makes sure what has been written to a directory's entries is on disk.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

impl Store {
    /// Where all the blobs are kept: a directory beside the store.
    pub(crate) fn blob_root(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(".blobs");
        PathBuf::from(name)
    }

    /// Where the account's blobs are kept. A DID has no slash and does not
    /// begin with a dot, so it is one safe name in a directory, unless it is
    /// longer than a file name may be, as a `did:web` can be: then the name
    /// is its hash.
    fn blob_dir(&self, account: &Account) -> PathBuf {
        if account.did.len() <= 200 {
            return self.blob_root().join(&account.did);
        }
        let mut name = String::from("did-");
        for byte in solarpds_drisl::sha256(account.did.as_bytes()) {
            name.push_str(&format!("{byte:02x}"));
        }
        self.blob_root().join(name)
    }

    /// The blob with this CID, if it is here and a record in the account
    /// refers to it. A blob nothing refers to is not served, as in the
    /// reference implementation.
    pub fn blob(&self, account: &Account, cid: &Cid) -> Result<Option<BlobInfo>, Error> {
        let found: Option<(String, i64)> = self
            .conn
            .prepare_cached(
                "SELECT mime, size FROM blob WHERE account = ?1 AND cid = ?2
                 AND EXISTS (SELECT 1 FROM record_blob WHERE account = ?1 AND cid = ?2)",
            )?
            .query_row((account.id, cid.as_bytes().as_slice()), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((mime, size)) = found else {
            return Ok(None);
        };
        Ok(Some(BlobInfo {
            cid: *cid,
            mime,
            size: u64::try_from(size).map_err(|_| Error::Corrupt("a blob's size is negative"))?,
            path: self.blob_dir(account).join(cid.to_string()),
        }))
    }

    /// Up to `limit` blobs that records in the account refer to, in order of
    /// CID, starting just past `after`. With `since`, only those referred to
    /// by records written after that revision. Whether each blob is here is
    /// not asked: this lists what the repo needs.
    pub fn list_blobs(
        &self,
        account: &Account,
        since: Option<Tid>,
        after: Option<&Cid>,
        limit: usize,
    ) -> Result<Vec<Cid>, Error> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        // An empty value sorts before every CID.
        let after: &[u8] = after.map_or(&[], |cid| cid.as_bytes().as_slice());
        let mut out = Vec::new();
        let mut push = |row: &rusqlite::Row<'_>| -> Result<(), Error> {
            let bytes = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
            out.push(
                Cid::from_bytes(bytes).map_err(|_| Error::Corrupt("a stored CID is malformed"))?,
            );
            Ok(())
        };
        match since {
            None => {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT DISTINCT cid FROM record_blob
                     WHERE account = ?1 AND cid > ?2 ORDER BY cid LIMIT ?3",
                )?;
                let mut rows = stmt.query((account.id, after, limit))?;
                while let Some(row) = rows.next()? {
                    push(row)?;
                }
            }
            Some(since) => {
                let since = rev_value(since).unwrap_or(i64::MAX);
                let mut stmt = self.conn.prepare_cached(
                    "SELECT DISTINCT b.cid FROM record r JOIN record_blob b
                       ON b.account = r.account AND b.collection = r.collection AND b.rkey = r.rkey
                     WHERE r.account = ?1 AND r.rev > ?2 AND b.cid > ?3
                     ORDER BY b.cid LIMIT ?4",
                )?;
                let mut rows = stmt.query((account.id, since, after, limit))?;
                while let Some(row) = rows.next()? {
                    push(row)?;
                }
            }
        }
        Ok(out)
    }

    /// Takes in a blob that a record in the account refers to.
    ///
    /// The bytes are written to a scratch file and hashed as they arrive,
    /// and kept only if some record refers to their CID and no record gives
    /// it a different size. The file is on disk before the store says the
    /// blob is here, so a power cut can leave a stray file and never a
    /// missing one.
    pub fn add_blob(
        &self,
        account: &Account,
        input: &mut dyn Read,
    ) -> Result<BlobAdded, BlobError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = self.blob_dir(account);
        fs::create_dir_all(&dir).map_err(Error::from)?;
        let mut scratch = Scratch {
            path: dir.join(format!(
                ".incoming-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            )),
            keep: false,
        };
        let mut file = File::create(&scratch.path).map_err(Error::from)?;
        let mut hasher = CidHasher::new();
        let mut size = 0u64;
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = match input.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(Error::from(e).into()),
            };
            let piece = chunk.get(..n).unwrap_or_default();
            size += n as u64;
            if size > MAX_BLOB_LEN {
                return Err(BlobError::TooLarge);
            }
            hasher.update(piece);
            file.write_all(piece).map_err(Error::from)?;
        }
        let cid = hasher.finish(Codec::Raw);

        // What the records say about it. Each reference with a size must
        // agree with the bytes.
        let mut stmt = self.conn.prepare_cached(
            "SELECT mime, size FROM record_blob WHERE account = ?1 AND cid = ?2
             ORDER BY collection, rkey",
        )?;
        let refs: Vec<(String, Option<i64>)> = stmt
            .query_map((account.id, cid.as_bytes().as_slice()), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<Result<_, _>>()?;
        let Some((mime, _)) = refs.first() else {
            return Err(BlobError::NotReferenced(cid));
        };
        if let Some(expected) = refs
            .iter()
            .filter_map(|(_, size)| *size)
            .find(|expected| u64::try_from(*expected).ok() != Some(size))
        {
            return Err(BlobError::WrongSize {
                cid,
                expected,
                found: size,
            });
        }
        let info = BlobInfo {
            cid,
            mime: mime.clone(),
            size,
            path: dir.join(cid.to_string()),
        };
        // Here already, whole. A file that has been cut short or damaged is
        // replaced by the bytes just checked.
        let whole = file_holds(&info.path, &cid, size);
        if self.blob(account, &cid)?.is_some() && whole {
            return Ok(BlobAdded::AlreadyHere(info));
        }

        file.sync_all().map_err(Error::from)?;
        drop(file);
        fs::rename(&scratch.path, &info.path).map_err(Error::from)?;
        scratch.keep = true;
        sync_dir(&dir).map_err(Error::from)?;
        let size = i64::try_from(size).map_err(|_| BlobError::TooLarge)?;
        self.conn
            .prepare_cached(
                "INSERT OR REPLACE INTO blob (account, cid, mime, size) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute((account.id, cid.as_bytes().as_slice(), &info.mime, size))?;
        Ok(BlobAdded::Added(info))
    }
}
