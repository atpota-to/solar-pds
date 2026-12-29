//! Blobs: the images and videos records refer to.
//!
//! A blob's bytes are a file, `<store>.blobs/<did>/<cid>`, beside the store,
//! so that a backup is still a copy of files. The store keeps two tables: the
//! blobs that are here, and which records refer to which blobs. A blob can be
//! referred to and not be here: an imported repo brings its records and not
//! its blobs, which come afterwards.
//!
//! Those are the public records. Something else that needs a blob says so with
//! a hold on it, in a table of its own: the blob is then kept, and taken in,
//! as one a record refers to is, and is not served to everybody. What a hold
//! says of the blob is what somebody wrote in a space, which nobody has
//! checked, so it decides nothing against what an upload says of itself.
//!
//! A blob can also be here before any record refers to it, as for a new
//! post: the image goes first and the record after. One that no record has
//! taken up within [`KEEP_UNUSED_MICROS`] is removed the next time the store
//! is opened, and so is one whose last record has gone.

use crate::{Account, Error, Store, rev_value};
use rusqlite::{Connection, OptionalExtension, Statement};
use solarpds_drisl::{Cid, CidHasher, Codec};
use solarpds_repo::blob_refs;
use solarpds_syntax::Tid;
use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// The largest blob that is taken in, in bytes. The reference PDS allows
/// videos of 100 MB.
pub const MAX_BLOB_LEN: u64 = 128 * 1024 * 1024;

/// How long a blob that no record refers to is kept, in microseconds: an
/// hour. The time is the clock's when it was taken in, so a clock put right
/// by days in between can cut this short; the blob then has to be taken in
/// again.
pub const KEEP_UNUSED_MICROS: u64 = 60 * 60 * 1_000_000;

/// How many of a blob's first bytes are kept while it is taken in, for whoever
/// asks what it is: see [`Intake::start`]. The word that tells a WebM from the
/// rest of its family stands within the first forty.
const START_LEN: usize = 64;

/// A blob that is here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobInfo {
    /// Its CID.
    pub cid: Cid,
    /// Its MIME type: what the public records that referred to it when it was
    /// taken in give, or, if none did, what it was taken in as.
    pub mime: String,
    /// Its size in bytes.
    pub size: u64,
    /// Where its bytes are.
    pub path: PathBuf,
}

/// What is known of a blob that comes before any record shows it.
#[derive(Debug, Clone, Copy)]
pub struct Upload<'a> {
    /// The MIME type that whoever sent it gave.
    pub said: &'a str,
    /// The one it is kept as, if no record decides.
    pub mime: &'a str,
    /// When it came, in microseconds.
    pub now: i64,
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
    /// What was offered could not be read to its end.
    Input(std::io::Error),
    /// No record in the account refers to a blob with these bytes.
    NotReferenced(Cid),
    /// A public record gives the blob a different size from the bytes offered.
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
            BlobError::Input(e) => write!(f, "file: {e}"),
            BlobError::NotReferenced(cid) => write!(
                f,
                "no record in the repo refers to {cid}, and no MIME type was given to keep it for one"
            ),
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
/// was left by a crash, a kill or a power cut. A process taking a blob in
/// holds a lock on its scratch file, so one that can be locked here is no
/// longer being written. The lock is the kernel's, so this holds for
/// processes in other containers too, whatever their process numbers.
///
/// The folders are closed to others on the way, where they are not: see
/// [`make_dir`]. `store` is the store's file.
pub(crate) fn clear_stale(root: &Path, store: &Path) {
    let Ok(accounts) = fs::read_dir(root) else {
        return;
    };
    #[cfg(unix)]
    let owner = fs::metadata(store).map(|meta| std::os::unix::fs::MetadataExt::uid(&meta));
    #[cfg(not(unix))]
    let _ = store;
    for account in accounts.flatten() {
        #[cfg(unix)]
        if let Ok(owner) = owner {
            close_dir(&account, owner);
        }
        let Ok(files) = fs::read_dir(account.path()) else {
            continue;
        };
        for file in files.flatten() {
            let scratch = file
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(".incoming-"));
            // Opening a pipe waits for whoever writes into it, and whoever the server
            // runs as could put one here.
            if !scratch || !file.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            // A file that cannot be opened or locked is left as it is.
            if let Ok(open) = File::open(file.path())
                && (crate::LONE || open.try_lock().is_ok())
            {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

/// Makes a folder that blobs are kept in, if it is not there, for its owner
/// alone. What people keep in spaces is among them, and the folder is what
/// keeps it from everybody else on the machine: nobody else gets to a file in
/// it, whatever that file's own mode. The files are therefore made as any
/// other.
///
/// A command may be run as root on the store of a server that runs as somebody
/// else, who has to be able to read what it brings. So a folder that it makes is
/// given to whoever has the store's file, `store`, and each file that it makes
/// in one too: see [`give`]. One that is there already stays whose it is.
pub(crate) fn make_dir(dir: &Path, store: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(dir) {
        Ok(()) => {}
        // It is there, or is a link to one that is, on a larger disk say.
        Err(_) if dir.is_dir() => return Ok(()),
        Err(e) => return Err(e),
    }
    // Not what a link leads to, should one have been put in its place.
    if let Ok(made) = File::open(dir)
        && still_named(&made, dir)
    {
        give(&made, store);
    }
    Ok(())
}

/// Refuses an account's folder, `dir`, that is a link to a folder which is not
/// the store owner's, where this process does not run as the owner. The owner
/// can put a link there to any folder of root's, and a command that is run as
/// root would make a file in it for them, of bytes that others chose. A server
/// that runs as the owner goes through any link: it can do no more than they can.
///
/// Whose the link is does not matter. One that root made can lead by way of a
/// folder of the owner's, who can have it lead elsewhere from there. That it helps
/// as well to give them the folder is not said to whoever is refused: where the
/// owner chose the folder, that is what they are after.
///
/// Who this process runs as is what `/proc` says. Where there is none, nothing
/// is refused. A link that is put there after this look is not seen.
pub(crate) fn not_led_away(dir: &Path, store: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fs::symlink_metadata(dir)?.is_symlink()
            && let Ok(this) = fs::metadata("/proc/self")
        {
            let owner = fs::metadata(store)?.uid();
            if this.uid() != owner && fs::metadata(dir)?.uid() != owner {
                return Err(std::io::Error::new(
                    ErrorKind::PermissionDenied,
                    format!(
                        "{} is a link to a folder that is not the store owner's, so only they \
                         may put files there through it: run this as whoever has the store",
                        dir.display()
                    ),
                ));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (dir, store);
    Ok(())
}

/// Gives a file or a folder that was made just now to whoever has the store's
/// file, `store`, as SQLite does with the files it makes beside it. Where that
/// cannot be, it stays with whoever made it.
pub(crate) fn give(made: &File, store: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, fchown};
        if let (Ok(meta), Ok(store)) = (made.metadata(), fs::metadata(store))
            && meta.uid() != store.uid()
        {
            let _ = fchown(made, Some(store.uid()), Some(store.gid()));
        }
    }
    #[cfg(not(unix))]
    let _ = (made, store);
}

/// Closes an account's folder that was made before [`make_dir`] made them
/// closed. One that is not the store's owner's is left as it is, since the
/// server might then not get in itself, and so is whatever else is kept beside
/// them. It is as good as can be had: a disk that keeps no modes keeps no store
/// from being opened.
#[cfg(unix)]
fn close_dir(entry: &fs::DirEntry, owner: u32) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let open = |meta: &fs::Metadata| {
        meta.is_dir() && meta.uid() == owner && meta.permissions().mode() & 0o077 != 0
    };
    let account = entry.file_name().as_encoded_bytes().starts_with(b"did");
    // A link is not followed. What is changed is what was opened, looked at
    // once more, and not whatever has the name by then.
    if account
        && entry.metadata().is_ok_and(|meta| open(&meta))
        && let Ok(dir) = File::open(entry.path())
        && let Ok(meta) = dir.metadata()
        && open(&meta)
    {
        let closed = meta.permissions().mode() & 0o7700;
        let _ = dir.set_permissions(fs::Permissions::from_mode(closed));
    }
}

/// A blob part way in: see [`Store::begin_blob`].
pub struct Intake {
    dir: PathBuf,
    scratch: Scratch,
    file: File,
    hasher: CidHasher,
    size: u64,
    /// The first bytes that came, up to [`START_LEN`] of them.
    start: Vec<u8>,
    /// What [`Intake::settle`] found, once it has been called.
    settled: Option<Settled>,
}

/// The bytes taken in, readied for [`Store::finish_blob`].
struct Settled {
    cid: Cid,
    /// Whether a file of that CID was already in place, whole.
    whole_here: bool,
}

impl Intake {
    /// Takes the bytes `input` gives, to its end, onto what is already
    /// here. Refused once there are more than [`MAX_BLOB_LEN`].
    pub fn take(&mut self, input: &mut dyn Read) -> Result<(), BlobError> {
        if self.settled.is_some() {
            return Err(
                Error::from(std::io::Error::other("the bytes were settled already")).into(),
            );
        }
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = match input.read(&mut chunk) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(BlobError::Input(e)),
            };
            let piece = chunk.get(..n).unwrap_or_default();
            self.size += n as u64;
            if self.size > MAX_BLOB_LEN {
                return Err(BlobError::TooLarge);
            }
            // They may come one at a time.
            let wanted = START_LEN.saturating_sub(self.start.len());
            self.start.extend(piece.iter().take(wanted));
            self.hasher.update(piece);
            self.file.write_all(piece).map_err(Error::from)?;
        }
    }

    /// How the blob begins, as far as it has come: up to 64 bytes, which say of
    /// many files what they are.
    pub fn start(&self) -> &[u8] {
        &self.start
    }

    /// How many bytes have been taken.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// What they are called, once [`Intake::settle`] has worked it out.
    pub fn cid(&self) -> Option<&Cid> {
        self.settled.as_ref().map(|settled| &settled.cid)
    }

    /// Whether the very same bytes were in place already, whole, when [`Intake::settle`]
    /// looked: then they take no more room.
    pub fn is_here(&self) -> bool {
        self.settled
            .as_ref()
            .is_some_and(|settled| settled.whole_here)
    }

    /// Readies what has been taken for [`Store::finish_blob`]: works out its
    /// CID, puts the bytes on disk for good, and, if a file of that CID is
    /// already in place, reads it to see that it is whole. These are the slow
    /// parts of finishing, and need nothing of the store: done first, they
    /// keep the store free for others while they take seconds, as syncing
    /// 100 MB to an SD card does. Nothing more can be taken after.
    /// `finish_blob` does this itself if it has not been done.
    pub fn settle(&mut self) -> Result<(), BlobError> {
        if self.settled.is_some() {
            return Ok(());
        }
        let cid = self.hasher.clone().finish(Codec::Raw);
        self.file.sync_all().map_err(Error::from)?;
        let whole_here = file_holds(&self.dir.join(cid.to_string()), &cid, self.size);
        self.settled = Some(Settled { cid, whole_here });
        Ok(())
    }
}

impl fmt::Debug for Intake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Intake")
            .field("size", &self.size)
            .finish_non_exhaustive()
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

/// Whether an upload of this MIME type says what the bytes are. The one that a
/// file has whose sender gave none does not, and nor does what stands for any.
fn says_what_it_is(mime: &str) -> bool {
    !matches!(mime, "application/octet-stream" | "*/*")
}

/// Whether `path` still names the open `file`, and not a link to it.
pub(crate) fn still_named(file: &File, path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (file.metadata(), fs::symlink_metadata(path)) {
            (Ok(held), Ok(named)) => (held.dev(), held.ino()) == (named.dev(), named.ino()),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (file, path);
        true
    }
}

/// Makes sure what has been written to a directory's entries is on disk.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

/// What the folder of an account's blobs is called: see [`Store::blob_dir`].
pub(crate) fn folder_name(did: &str) -> String {
    match did.len() {
        ..=200 => did.to_owned(),
        _ => hashed_name(did),
    }
}

/// What it is called where its DID cannot be a name.
pub(crate) fn hashed_name(did: &str) -> String {
    name_of_hash("did-", did.as_bytes())
}

/// A name that has the hash of something in it.
pub(crate) fn name_of_hash(begins: &str, of: &[u8]) -> String {
    let mut name = String::from(begins);
    for byte in solarpds_drisl::sha256(of) {
        name.push_str(&format!("{byte:02x}"));
    }
    name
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
    pub(crate) fn blob_dir(&self, account: &Account) -> PathBuf {
        self.blob_dir_of(&account.did)
    }

    /// The same for the account that a DID has or had.
    pub(crate) fn blob_dir_of(&self, did: &str) -> PathBuf {
        self.blob_root().join(folder_name(did))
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

    /// Takes in a blob that a record in the account refers to, or that is
    /// held for one in a space, as after an import.
    ///
    /// The bytes are written to a scratch file and hashed as they arrive,
    /// and kept only if some record refers to their CID and no public record
    /// gives it a different size. The MIME type is that of the first public
    /// record, or else the one it is held as. The file is on disk before the
    /// store says the blob is here, so a power cut can leave a stray file and
    /// never a missing one.
    pub fn add_blob(
        &self,
        account: &Account,
        input: &mut dyn Read,
    ) -> Result<BlobAdded, BlobError> {
        self.take_in(account, input, None)
    }

    /// Takes in a blob for a record about to be written, as a client
    /// uploads an image before the post that shows it.
    ///
    /// If a public record already refers to the blob, this is
    /// [`Store::add_blob`], and the record's MIME type wins over `mime`. If it
    /// is only held for a record in a space, `mime` wins, unless it says no
    /// more than that these are bytes. Otherwise the blob is kept as `mime` and
    /// not served; a record that refers to it within [`KEEP_UNUSED_MICROS`] of
    /// `now_micros`, with the same MIME type and size, makes it the record's.
    /// Taking the same bytes in again starts the time again.
    ///
    /// One that is here already, for a record or a hold, stays what it is.
    pub fn upload_blob(
        &self,
        account: &Account,
        input: &mut dyn Read,
        mime: &str,
        now_micros: u64,
    ) -> Result<BlobAdded, BlobError> {
        let now = i64::try_from(now_micros).map_err(|_| Error::Corrupt("a time out of range"))?;
        let said = mime;
        self.take_in(account, input, Some(Upload { said, mime, now }))
    }

    fn take_in(
        &self,
        account: &Account,
        input: &mut dyn Read,
        unreferenced: Option<Upload<'_>>,
    ) -> Result<BlobAdded, BlobError> {
        let mut intake = self.begin_blob(account)?;
        intake.take(input)?;
        self.finish_blob(account, intake, unreferenced)
    }

    /// Begins taking in a blob for the account: a scratch file beside its
    /// blobs, which [`Intake::take`] fills without touching the database, so
    /// that a slow upload can be read with nothing locked. Then
    /// [`Store::finish_blob`].
    pub fn begin_blob(&self, account: &Account) -> Result<Intake, BlobError> {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = self.blob_dir(account);
        make_dir(&self.blob_root(), &self.path).map_err(Error::from)?;
        make_dir(&dir, &self.path).map_err(Error::from)?;
        not_led_away(&dir, &self.path).map_err(Error::from)?;
        // The scratch file is locked until it has its own name, so that
        // another process opening the store does not take it for one left
        // behind. That process may have removed it in the moment before it
        // was locked, so the name is checked to still be this file, and a
        // new one tried if not.
        let (scratch, file) = {
            let mut attempts = 0;
            loop {
                // Made new, never opened over another's: two processes in
                // two containers can have the same number, and the count
                // starts again in each. Something random makes a clash
                // unlikely, and a clash is passed over, not truncated.
                attempts += 1;
                let path = dir.join(format!(
                    ".incoming-{}-{}-{:016x}",
                    std::process::id(),
                    COUNTER.fetch_add(1, Ordering::Relaxed),
                    u64::from_le_bytes(crate::session::random::<8>()?)
                ));
                let file = match fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                {
                    Ok(file) => file,
                    Err(e) if e.kind() == ErrorKind::AlreadyExists && attempts < 8 => continue,
                    Err(e) => return Err(Error::from(e).into()),
                };
                let scratch = Scratch { path, keep: false };
                give(&file, &self.path);
                if !crate::LONE {
                    file.lock().map_err(Error::from)?;
                }
                if still_named(&file, &scratch.path) || attempts >= 8 {
                    break (scratch, file);
                }
            }
        };
        Ok(Intake {
            dir,
            scratch,
            file,
            hasher: CidHasher::new(),
            start: Vec::new(),
            settled: None,
            size: 0,
        })
    }

    /// Ends taking in a blob begun with [`Store::begin_blob`]: as
    /// [`Store::add_blob`] with no `unreferenced`, as
    /// [`Store::upload_blob`] with it.
    pub fn finish_blob(
        &self,
        account: &Account,
        intake: Intake,
        unreferenced: Option<Upload<'_>>,
    ) -> Result<BlobAdded, BlobError> {
        let mut intake = intake;
        intake.settle()?;
        let Intake {
            dir,
            mut scratch,
            file,
            size,
            settled,
            ..
        } = intake;
        let Some(Settled { cid, whole_here }) = settled else {
            return Err(Error::Corrupt("an upload was not settled").into());
        };

        // What the records say about it, the public ones first and then what
        // a module holds it for.
        let mut stmt = self.conn.prepare_cached(
            "SELECT mime, size, held FROM (
               SELECT 0 AS held, collection, rkey, mime, size FROM record_blob
               WHERE account = ?1 AND cid = ?2
               UNION ALL
               SELECT 1, module, '', mime, size FROM blob_hold
               WHERE account = ?1 AND cid = ?2)
             ORDER BY held, collection, rkey",
        )?;
        let refs: Vec<(String, Option<i64>, bool)> = stmt
            .query_map((account.id, cid.as_bytes().as_slice()), |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        let (mime, added) = match (refs.first(), unreferenced) {
            // Any app that may write in one space can say there what it likes
            // of a file, one that is not here included, and what another app
            // uploads is not to depend on that. Where the two say the same it
            // stays that, whatever the bytes are: the record could not be saved
            // again if the file it shows became something else.
            (Some((held, _, true)), Some(Upload { said, mime, .. }))
                if says_what_it_is(said) && said != held =>
            {
                (mime.to_owned(), None)
            }
            (Some((mime, _, _)), _) => (mime.clone(), None),
            (None, Some(Upload { mime, now, .. })) => (mime.to_owned(), Some(now)),
            (None, None) => return Err(BlobError::NotReferenced(cid)),
        };
        // Each public reference with a size must agree with the bytes. That a
        // hold does not is for the same reason nothing against them.
        if let Some(expected) = refs
            .iter()
            .filter(|(_, _, held)| !held)
            .filter_map(|(_, size, _)| *size)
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
            mime,
            size,
            path: dir.join(cid.to_string()),
        };
        // Here already, whole. A file that has been cut short or damaged is
        // replaced by the bytes just checked. It was read when the bytes
        // were settled; that it is still there, at its length, is checked
        // again now that the store is held.
        let whole = whole_here
            && fs::metadata(&info.path)
                .map(|m| m.len() == size)
                .unwrap_or(false);
        if whole
            && !refs.is_empty()
            && let Some((mime, _)) = self.blob_held(account, &cid)?
        {
            // As what it is here, which the next record that shows it has to
            // give.
            return Ok(BlobAdded::AlreadyHere(BlobInfo { mime, ..info }));
        }

        let size = i64::try_from(size).map_err(|_| BlobError::TooLarge)?;
        // The file goes into place and its row in under the write lock, so
        // that a cleanup in another process cannot remove the file between
        // the two: see `clear_unused_blobs`.
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        crate::power::open_for_writes(&tx)?;
        fs::rename(&scratch.path, &info.path).map_err(Error::from)?;
        scratch.keep = true;
        sync_dir(&dir).map_err(Error::from)?;
        tx.prepare_cached(
            "INSERT OR REPLACE INTO blob (account, cid, mime, size, added)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute((
            account.id,
            cid.as_bytes().as_slice(),
            &info.mime,
            size,
            added,
        ))?;
        tx.commit()?;
        drop(file);
        Ok(BlobAdded::Added(info))
    }

    /// Whether a record in the account refers to a blob with this CID, one in
    /// a space included, here or not. One that is needed is not let go.
    pub fn blob_needed(&self, account: &Account, cid: &Cid) -> Result<bool, Error> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM record_blob WHERE account = ?1 AND cid = ?2)
                     OR EXISTS (SELECT 1 FROM blob_hold WHERE account = ?1 AND cid = ?2)",
            )?
            .query_row((account.id, cid.as_bytes().as_slice()), |row| row.get(0))?)
    }

    /// The MIME type and size of a blob that is here, whether or not a
    /// record refers to it yet.
    ///
    /// A row whose file is gone is not a blob that is here. A cleanup cut
    /// short can leave one, and a record must not take it up: the client
    /// is told the blob is not here, and takes it in again.
    pub fn blob_held(&self, account: &Account, cid: &Cid) -> Result<Option<(String, i64)>, Error> {
        let found: Option<(String, i64)> = self
            .conn
            .prepare_cached("SELECT mime, size FROM blob WHERE account = ?1 AND cid = ?2")?
            .query_row((account.id, cid.as_bytes().as_slice()), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        Ok(found.filter(|_| self.blob_dir(account).join(cid.to_string()).exists()))
    }

    /// How many blobs records in the account refer to, here or not.
    pub fn referenced_blob_count(&self, account: &Account) -> Result<usize, Error> {
        let n: i64 = self
            .conn
            .prepare_cached("SELECT count(DISTINCT cid) FROM record_blob WHERE account = ?1")?
            .query_row([account.id], |row| row.get(0))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// How many of those are not here. Whoever brings a repo says what its records refer to,
    /// which may be millions: they are counted without any of them being held.
    pub fn missing_blob_count(&self, account: &Account) -> Result<usize, Error> {
        let n: i64 = self
            .conn
            .prepare_cached(
                "SELECT count(DISTINCT r.cid) FROM record_blob r
                 WHERE r.account = ?1
                   AND NOT EXISTS (SELECT 1 FROM blob b
                                   WHERE b.account = r.account AND b.cid = r.cid)",
            )?
            .query_row([account.id], |row| row.get(0))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// The blobs records in the account refer to that are not here, in
    /// order of CID: what a move must still copy.
    pub fn missing_blobs(&self, account: &Account) -> Result<Vec<Cid>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT r.cid FROM record_blob r
             WHERE r.account = ?1
               AND NOT EXISTS (SELECT 1 FROM blob b WHERE b.account = r.account AND b.cid = r.cid)
             ORDER BY r.cid",
        )?;
        let mut rows = stmt.query([account.id])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let bytes = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
            out.push(
                Cid::from_bytes(bytes).map_err(|_| Error::Corrupt("a stored CID is malformed"))?,
            );
        }
        Ok(out)
    }

    /// Up to `limit` of the same, from just past `after`, each with the path of one
    /// record that refers to it: for a tool that has another server's list of them.
    pub fn missing_blobs_after(
        &self,
        account: &Account,
        after: Option<&Cid>,
        limit: u32,
    ) -> Result<Vec<(Cid, String)>, Error> {
        // An empty value sorts before every CID.
        let after: &[u8] = after.map_or(&[], |cid| cid.as_bytes().as_slice());
        let mut stmt = self.conn.prepare_cached(
            "SELECT r.cid, min(r.collection || '/' || r.rkey) FROM record_blob r
             WHERE r.account = ?1 AND r.cid > ?2
               AND NOT EXISTS (SELECT 1 FROM blob b WHERE b.account = r.account AND b.cid = r.cid)
             GROUP BY r.cid ORDER BY r.cid LIMIT ?3",
        )?;
        let mut rows = stmt.query((account.id, after, limit))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let bytes = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
            out.push((crate::cid_column(bytes)?, row.get(1)?));
        }
        Ok(out)
    }

    /// The bytes of the account's blobs that no record refers to and nothing
    /// holds: uploads not yet taken up, and those left behind.
    pub fn unused_blob_bytes(&self, account: &Account) -> Result<u64, Error> {
        let total: i64 = self
            .conn
            .prepare_cached(
                "SELECT coalesce(sum(b.size), 0) FROM blob b
                 WHERE b.account = ?1
                   AND NOT EXISTS (SELECT 1 FROM record_blob r
                                   WHERE r.account = b.account AND r.cid = b.cid)
                   AND NOT EXISTS (SELECT 1 FROM blob_hold h
                                   WHERE h.account = b.account AND h.cid = b.cid)",
            )?
            .query_row([account.id], |row| row.get(0))?;
        Ok(u64::try_from(total).unwrap_or(0))
    }

    /// Removes the blobs that no record refers to and nothing holds, and that
    /// were taken in longer ago than [`KEEP_UNUSED_MICROS`] before `now_micros`, files
    /// and all, and returns how many. Blobs taken in before the time was
    /// kept count as old.
    pub fn clear_unused_blobs(&self, now_micros: u64) -> Result<usize, Error> {
        self.clear_unused(now_micros, None)
    }

    /// As [`Store::clear_unused_blobs`], when the store is opened: not if the
    /// power state may have been left from an earlier boot of the machine,
    /// as a battery that ran out leaves it, when the clock may not yet be
    /// right and the uploads waiting for a post are owed the hour they lost.
    /// A state with no boot, or on a machine whose kernel names none, may
    /// be: only a store never told, with no state, or one set in this boot
    /// is cleared. The hourly clearing makes up for it once writes are
    /// open.
    pub(crate) fn clear_unused_at_opening(&self, now_micros: u64) -> Result<usize, Error> {
        self.clear_unused(now_micros, Some(crate::power::boot_id()))
    }

    /// `boot`: when given, the boot of the machine this is, or none where
    /// the kernel names none.
    fn clear_unused(&self, now_micros: u64, boot: Option<Option<String>>) -> Result<usize, Error> {
        let cutoff =
            i64::try_from(now_micros.saturating_sub(KEEP_UNUSED_MICROS)).unwrap_or(i64::MAX);
        // Looked for first, so that opening the store needs no write lock
        // unless there is something to remove. None while writes are
        // closed: uploads waiting for their post may have had their hour run
        // out while the box slept, and waking gives them a fresh one
        // (`renew_unused_uploads`). Asked in the same query: reading the
        // state on its own when the store is opened took the server's
        // settled memory from 348 KiB to 416 (tools/measure-server.py).
        let mut found: Vec<(Account, Cid)> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT a.id, a.did, a.commit_cid, a.rev, a.data_cid, a.handle, b.cid
                 FROM blob b JOIN account a ON a.id = b.account
                 WHERE (b.added IS NULL OR b.added < ?1)
                   AND NOT EXISTS (SELECT 1 FROM record_blob r
                                   WHERE r.account = b.account AND r.cid = b.cid)
                   AND NOT EXISTS (SELECT 1 FROM blob_hold h
                                   WHERE h.account = b.account AND h.cid = b.cid)
                   AND NOT EXISTS (SELECT 1 FROM power WHERE id = 1
                                   AND (state IN ('winding-down', 'waking', 'asleep')
                                        OR (?2 AND (boot IS NULL OR boot IS NOT ?3))))",
            )?;
            let at_opening = boot.is_some();
            let mut rows = stmt.query((cutoff, at_opening, boot.flatten()))?;
            while let Some(row) = rows.next()? {
                let bytes = row.get_ref(6)?.as_blob().map_err(rusqlite::Error::from)?;
                let cid = Cid::from_bytes(bytes)
                    .map_err(|_| Error::Corrupt("a stored CID is malformed"))?;
                found.push((crate::account_row(row)?, cid));
            }
        }
        if found.is_empty() {
            return Ok(0);
        }
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let mut gone = 0;
        for (account, cid) in found {
            // Asked again under the lock: a record may have taken it up, or
            // it may have been taken in again.
            let removed = tx
                .prepare_cached(
                    "DELETE FROM blob WHERE account = ?2 AND cid = ?3
                       AND (added IS NULL OR added < ?1)
                       AND NOT EXISTS (SELECT 1 FROM record_blob r
                                       WHERE r.account = ?2 AND r.cid = ?3)
                       AND NOT EXISTS (SELECT 1 FROM blob_hold h
                                       WHERE h.account = ?2 AND h.cid = ?3)",
                )?
                .execute((cutoff, account.id, cid.as_bytes().as_slice()))?;
            if removed > 0 {
                // The file goes under the same lock as its row, so that
                // taking the same bytes in again, which puts its file in
                // place under that lock too, cannot cross this. A crash
                // before the commit leaves the row without its file, but
                // the row is one no record refers to, which is never
                // served, and the next opening of the store removes it.
                let _ = fs::remove_file(self.blob_dir(&account).join(cid.to_string()));
                gone += 1;
            }
        }
        tx.commit()?;
        Ok(gone)
    }
}
