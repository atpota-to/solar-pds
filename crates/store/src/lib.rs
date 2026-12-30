//! Where repos live on disk: one SQLite file.
//!
//! The layout follows the build plan. Records are stored whole, keyed by
//! account, collection and record key, so reading or listing them never
//! touches the tree. Tree nodes are stored by CID. A full export is two table
//! scans.
//!
//! Everything that handles a whole repo, import and export, works a block at
//! a time, so its memory use does not depend on the size of the repo.

mod ahead;
mod aside;
mod begun;
mod blob;
mod chain;
mod codes;
mod copying;
mod delete;
mod door;
mod elsewhere;
mod error;
mod export;
mod front;
mod here;
mod import;
mod keys;
mod oauth;
mod operation;
mod page;
mod power;
pub mod readings;
mod row;
mod schema;
mod served;
mod session;
mod settle;
pub mod space;
mod spare;
mod status;
mod still;
mod write;

pub use begun::Begun;
pub use blob::{BlobAdded, BlobError, BlobInfo, Intake, KEEP_UNUSED_MICROS, MAX_BLOB_LEN, Upload};
pub use chain::{Chain, Known, Link, Order, Seen, Signed};
pub use codes::Codes;
pub use copying::{Copies, CopyMade, Copying, Stop};
pub use door::{
    DOOR_BYTES, DOOR_HOURS, Destination, Door, DoorId, MAX_DOOR_HOURS, SPACES_AFTER_MICROS, Terms,
};
pub use elsewhere::{Compared, Difference, Differs, Elsewhere, Since, Stand, preferences_digest};
pub use error::{Error, ImportError};
pub use export::{Export, ExportReport};
pub use front::USUAL_LINE;
pub use here::{AccountHere, AllHere};
pub use import::{ImportOptions, ImportReport, MAX_BLOCK_LEN};
pub use keys::Keys;
pub use oauth::{
    Approved, CODE_MICROS, Change, ClientKey, KEYED_IDLE, MAX_OAUTH_SESSIONS, NewSession,
    OauthSession, PasswordShape, SessionId, account_password, password_shape,
};
pub use operation::{Before, By, Copied, Here, Maker, Operation, Then};
pub use power::{Power, PowerState, hold_writes};
pub use served::Served;
pub use session::{AppPassword, MAX_APP_PASSWORDS, PasswordSessions, Refreshed, random};
pub use settle::{Done, Settled};
pub use spare::{SPARE_BYTES, give_up as give_up_room};
pub use status::DEACTIVATED;
pub use still::{NoWrites, RUN_MICROS, Why};
pub use write::{
    BlobDifference, Committed, Expect, MAX_EVENTS_KEPT, MAX_LOG_BYTES, NUMBERS_PAST, NextEvents,
    RecordWrite, WriteError,
};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use solarpds_drisl::Cid;
use solarpds_mst::BlockStore;
use solarpds_syntax::Tid;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};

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
    /// The account's handle, lowercase, once the owner has given it.
    pub handle: Option<String>,
}

/// A record and the CID that names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// The record's CID.
    pub cid: Cid,
    /// The record's bytes, in DRISL.
    pub bytes: Vec<u8>,
}

/// What a server that listens at [`Store::poke_path`] is sent when an account has
/// become active. Any other byte says only that something was written.
pub const ACTIVE: u8 = 2;

/// An open store.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
    path: PathBuf,
    cache_kib: u32,
    listening: space::Listening,
    revoked: space::Revoked,
    /// Whether what ends something may use the room that is kept for a full disk.
    spare: std::cell::Cell<spare::Spare>,
    /// The exports that have begun and are not done.
    going: aside::All,
}

/// How a store is to be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opening {
    /// Made, if it is not there.
    OrMake,
    /// It has to be there.
    Existing,
    /// The same, and nothing is cleared away.
    Untidied,
}

/// Reads a CID out of a column.
fn cid_column(bytes: &[u8]) -> Result<Cid, Error> {
    Cid::from_bytes(bytes).map_err(|_| Error::Corrupt("a stored CID is malformed"))
}

/// An account from a row of `id, did, commit_cid, rev, data_cid, handle`.
fn account_row(row: &rusqlite::Row<'_>) -> Result<Account, Error> {
    Ok(Account {
        id: row.get(0)?,
        did: row.get(1)?,
        commit: cid_column(row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?)?,
        rev: rev_column(row.get(3)?)?,
        data: cid_column(row.get_ref(4)?.as_blob().map_err(rusqlite::Error::from)?)?,
        handle: row.get(5)?,
    })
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
    // A repo that can never be written to again is no use, so a revision is
    // only stored if some later revision exists to follow it.
    Tid::next(Some(rev), 0, 0)?;
    i64::try_from(rev.as_u64()).ok()
}

/// Whether there can be no other program than this one, as on a microcontroller: nobody else
/// has the store open, and there are no locks on files and no Unix sockets.
pub(crate) const LONE: bool = cfg!(target_os = "espidf");

/// Where there is no other program: the bytes that a store would send to its socket, and the
/// end at which the server hears them, until it has taken that.
type Words = (SyncSender<u8>, Mutex<Option<Receiver<u8>>>);

fn words() -> &'static Words {
    static WORDS: OnceLock<Words> = OnceLock::new();
    WORDS.get_or_init(|| {
        // A few wait, as on a socket. Whoever has not heard those looks anyway.
        let (say, hear) = mpsc::sync_channel(8);
        (say, Mutex::new(Some(hear)))
    })
}

/// Where the server hears of what is written to the store, if this program is the only one and
/// there is no socket for that. The first who asks gets it.
pub fn heard_here() -> Option<Receiver<u8>> {
    LONE.then(|| words().1.lock().ok()?.take()).flatten()
}

/// Makes the store's file, if it is not there, its owner's alone to read and
/// write. A store can hold signing keys, and SQLite gives the `-wal` and
/// `-shm` files it makes the database file's mode.
fn create_private(path: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
        {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Why SQLite cannot open the store at `path`, or only to read it. It has the same
/// words for every reason, so the store and the files beside it are opened here as
/// well, and what the system says of the first that cannot be is the reason, or
/// `otherwise` if all can. None is made. Each stays open until the last has been
/// tried, or it would not show that no more may be open.
///
/// Closing them lets go of every lock that another connection in this process has
/// on the same files, as POSIX has it. The program never has a store open twice.
fn not_opened(path: PathBuf, otherwise: std::io::Error) -> Error {
    // SQLite follows a link, and has the others beside the file that it leads to.
    let path = path.canonicalize().unwrap_or(path);
    let mut open = Vec::new();
    for beside in ["", "-journal", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(beside);
        let mut options = std::fs::File::options();
        match options.read(true).write(true).open(&name) {
            Ok(file) => open.push(file),
            // SQLite makes those beside it as it needs them.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !beside.is_empty() => {}
            Err(why) => {
                let path = name.into();
                return Error::NotOpened { path, why };
            }
        }
    }
    let why = otherwise;
    Error::NotOpened { path, why }
}

impl Store {
    /// Opens the store at `path`, creating it if it is not there. A new
    /// store is made readable by its owner alone.
    ///
    /// Refuses a file that is not a store, and one written by a newer version
    /// of this code. A file that is refused is not changed in any way.
    pub fn open(path: &Path) -> Result<Store, Error> {
        Self::open_with(path, Opening::OrMake)
    }

    /// Opens the store at `path`, which must already be there. Use this for
    /// anything that only reads, so that a mistyped path is an error and not
    /// a new, empty store.
    pub fn open_existing(path: &Path) -> Result<Store, Error> {
        Self::open_with(path, Opening::Existing)
    }

    /// Opens the store as [`Store::open_existing`] does, and leaves alone what that
    /// clears away as it goes: what an import, an upload or a deletion that was cut short
    /// has left, and what nobody has taken up. To look for it takes longer the more files
    /// there are, so this is for a command that is run every few minutes. Whatever else
    /// opens the store clears it.
    pub fn open_untidied(path: &Path) -> Result<Store, Error> {
        Self::open_with(path, Opening::Untidied)
    }

    fn open_with(path: &Path, how: Opening) -> Result<Store, Error> {
        // An absolute path is never mistaken by SQLite for a `file:` URI, and
        // it must be UTF-8 because the scratch database is attached by name.
        let path = std::path::absolute(path)?;
        if path.to_str().is_none() {
            return Err(Error::Path);
        }
        Self::open_at(path.clone(), how).map_err(|e| match e {
            Error::Io(why) => Error::NotOpened { path, why },
            // Opening can take a write too, as with a store of an older version.
            Error::Sqlite(why)
                if matches!(
                    why.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::CannotOpen | rusqlite::ErrorCode::ReadOnly)
                ) =>
            {
                not_opened(path, std::io::Error::other(why))
            }
            e => e,
        })
    }

    /// The store, if it can be written in, for a server. Where it cannot be, or one of
    /// the `-wal` and `-shm` files beside it, SQLite opens it to be read and says
    /// nothing. That is enough for a command that only reads.
    pub fn writable(self) -> Result<Store, Error> {
        if !self.conn.is_readonly(rusqlite::MAIN_DB)? && !self.is_closed_beside()? {
            return Ok(self);
        }
        let path = self.path.clone();
        drop(self);
        let otherwise = std::io::Error::other("it can only be read");
        Err(not_opened(path, otherwise))
    }

    /// Whether one of the files beside the store can only be read. SQLite finds that
    /// out as it begins a write, before it asks for the lock.
    fn is_closed_beside(&self) -> Result<bool, Error> {
        let is_closed =
            |e: &rusqlite::Error| e.sqlite_error_code() == Some(rusqlite::ErrorCode::ReadOnly);
        Ok(matches!(self.ready_to_write(), Err(Error::Sqlite(e)) if is_closed(&e)))
    }

    /// Whether a write could begin at this moment, found out without waiting. The error is
    /// one of [`Error::is_busy`] while another program, or another connection of this one,
    /// is writing.
    pub fn ready_to_write(&self) -> Result<(), Error> {
        Ok(self.at_once(|| self.conn.execute_batch("BEGIN IMMEDIATE; ROLLBACK"))??)
    }

    /// Has `act` do something with the store, and no write in there waits for another program
    /// that is writing: it fails with one of [`Error::is_busy`] and has done nothing. For
    /// whoever keeps others from the store meanwhile, and can let them have it before the next
    /// try. It is for one transaction: if that empties the log behind it, the next one waits.
    pub fn at_once<T>(&self, act: impl FnOnce() -> T) -> Result<T, Error> {
        self.conn.busy_timeout(std::time::Duration::ZERO)?;
        let done = act();
        self.conn.busy_timeout(schema::WAIT)?;
        Ok(done)
    }

    /// Gives back the memory of statements and pages that SQLite keeps for the next time, for
    /// whoever has asked much that is not asked again soon.
    pub fn give_memory_back(&self) {
        self.conn.flush_prepared_statement_cache();
        // It has them all still if this fails, and nothing else is wrong.
        let _ = self.conn.execute_batch("PRAGMA shrink_memory");
    }

    /// Refuses a store that has something else in the place of one of SQLite's own files.
    /// To open a pipe is to wait for whoever writes in it, and nobody may ever do so.
    fn has_files_beside(path: &Path) -> Result<(), Error> {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        for beside in ["-journal", "-wal", "-shm"] {
            let mut name = path.as_os_str().to_owned();
            name.push(beside);
            if std::fs::metadata(&name).is_ok_and(|meta| !meta.is_file()) {
                return Err(Error::NotOpened {
                    path: name.into(),
                    why: std::io::Error::other("it is not a plain file"),
                });
            }
        }
        Ok(())
    }

    /// Opens the store at a path that is absolute and UTF-8.
    fn open_at(path: PathBuf, how: Opening) -> Result<Store, Error> {
        let create = how == Opening::OrMake;
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
            create_private(&path)?;
        } else if !path.try_exists()? {
            return Err(Error::NoSuchStore);
        }
        Self::has_files_beside(&path)?;
        let conn = Connection::open_with_flags(&path, flags)?;
        let spaces = schema::prepare(&conn, create)?;
        let store = Store {
            conn,
            path,
            cache_kib: schema::CACHE_KIB,
            listening: space::Listening::default(),
            revoked: space::Revoked::default(),
            spare: std::cell::Cell::default(),
            going: aside::All::default(),
        };
        if how == Opening::Untidied {
            return Ok(store);
        }
        // Now that the file is known to be a store: an import or a blob that
        // was cut short leaves its scratch file behind.
        import::clear_stale(&store.path);
        blob::clear_stale(&store.blob_root(), &store.path);
        // Those of a copy that was put to use. One that stays as it is has its blobs missing,
        // and nothing else is wrong with the store.
        let _ = copying::name_folders(&store.conn, &store.blob_root());
        // Blobs no record took up. This is tidying: if another process holds
        // the write lock, it waits for the next time.
        // Not while writes are closed, which `clear_unused_blobs` sees for
        // itself.
        if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            let now = u64::try_from(now.as_micros()).unwrap_or(u64::MAX);
            let _ = store.clear_unused_at_opening(now);
            if spaces {
                store.clear_spare_rows(now);
            }
        }
        Ok(store)
    }

    /// Where the store is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Gives a file that was made just now beside the store to whoever has the store,
    /// as where root runs a command on one that the server has as somebody else. It has
    /// to be one that this process made, and not one that it found.
    pub fn give(&self, made: &std::fs::File) {
        blob::give(made, &self.path);
    }

    /// The Unix socket a running server listens on for word that another
    /// process has written to the store: `<store>.poke`.
    pub fn poke_path(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(".poke");
        PathBuf::from(name)
    }

    /// Tells a server running on this store, if there is one, that there are
    /// new events: one byte to its socket. Nothing happens if no server is
    /// listening. The server looks at the store itself, so the byte says
    /// nothing it has to believe.
    ///
    /// The byte is never waited for. A server that is not reading, as one
    /// stopped with Ctrl-Z, lets a few bytes queue and then no more; a full
    /// queue already holds a reason for it to look, so this one is dropped.
    pub(crate) fn announce(&self) {
        self.say(1);
    }

    /// The same with another byte, for word that the server cannot see in the
    /// store. It is lost if the queue is full.
    pub(crate) fn say(&self, what: u8) {
        if LONE {
            let _ = words().0.try_send(what);
            return;
        }
        #[cfg(unix)]
        if let Ok(socket) = std::os::unix::net::UnixDatagram::unbound()
            && socket.set_nonblocking(true).is_ok()
        {
            let _ = socket.send_to(&[what], self.poke_path());
        }
    }

    /// A number that changes whenever another connection, in this process
    /// or another, has committed to the store since this one last asked.
    pub fn data_version(&self) -> Result<i64, Error> {
        Ok(self
            .conn
            .query_row("PRAGMA data_version", [], |row| row.get(0))?)
    }

    /// Refuses unless the store and its `-wal` and `-shm` files are their
    /// owner's alone, and so is the folder that they are in. Checked before a
    /// signing key goes in, and before a secret is given out, as the server asks for
    /// when it starts.
    ///
    /// The folder may be root's as well. If the store is root's, it may be anybody's,
    /// since that is how it is in a container that runs as root on a folder from
    /// outside. A group may write in it that has the number of its owner, of the
    /// store's or of root: on many systems everybody has a group of their own, and may
    /// have folders made so without knowing it.
    pub(crate) fn check_private(&self) -> Result<(), Error> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // The store can be a link. The files beside it are where it leads to then.
            let real = std::fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
            let mut owner = 0;
            for suffix in ["-wal", "-shm", ""] {
                let mut name = real.clone().into_os_string();
                name.push(suffix);
                let Ok(meta) = std::fs::metadata(&name) else {
                    continue;
                };
                if meta.mode() & 0o077 != 0 {
                    return Err(Error::NotPrivate(name.into()));
                }
                owner = meta.uid();
            }
            for folder in [real.parent(), self.path.parent()].into_iter().flatten() {
                let Ok(meta) = std::fs::metadata(folder) else {
                    continue;
                };
                let (whose, group) = (meta.uid(), meta.gid());
                let theirs = [0, whose, owner].contains(&group);
                let others = meta.mode() & if theirs { 0o002 } else { 0o022 } != 0;
                if others || !(whose == owner || whose == 0 || owner == 0) {
                    return Err(Error::OpenFolder(folder.to_owned()));
                }
            }
        }
        Ok(())
    }

    /// Sets how much memory SQLite may use to cache pages of the store, in
    /// KiB. The default is 2 MiB. An import keeps a second cache of the same
    /// size for its scratch file.
    ///
    /// A smaller cache means more reads from storage and nothing else: the
    /// results are the same. SQLite keeps what the statement in hand needs
    /// whatever the limit, so a very small value is a request, not a
    /// guarantee.
    pub fn set_cache_kib(&mut self, kib: u32) -> Result<(), Error> {
        self.conn
            .pragma_update(None, "cache_size", -i64::from(kib))?;
        self.cache_kib = kib;
        Ok(())
    }

    /// Runs `read` with every read it makes seeing the store as it stood at
    /// one moment, whatever another connection commits meanwhile.
    ///
    /// Not for writing, and not to be nested: the store has one connection,
    /// and SQLite has one transaction per connection.
    pub fn snapshot<T, E: From<Error>>(
        &self,
        read: impl FnOnce(&Store) -> Result<T, E>,
    ) -> Result<T, E> {
        let tx = self.conn.unchecked_transaction().map_err(Error::from)?;
        let result = read(self)?;
        tx.commit().map_err(Error::from)?;
        Ok(result)
    }

    /// The account with this DID, if the store has it. One that was deleted it has not:
    /// see [`Store::deleted_accounts`].
    pub fn account(&self, did: &str) -> Result<Option<Account>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, did, commit_cid, rev, data_cid, handle FROM account
             WHERE did = ?1 AND status IS NOT 'deleted'",
        )?;
        let mut rows = stmt.query([did])?;
        rows.next()?.map(account_row).transpose()
    }

    /// The account with this handle, if the store has it. Handles are
    /// compared without regard to case.
    pub fn account_by_handle(&self, handle: &str) -> Result<Option<Account>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, did, commit_cid, rev, data_cid, handle FROM account WHERE handle = ?1",
        )?;
        let mut rows = stmt.query([handle.to_ascii_lowercase()])?;
        rows.next()?.map(account_row).transpose()
    }

    /// The account's DID document, as canonical DRISL, if the owner has
    /// given it.
    pub fn did_doc(&self, account: &Account) -> Result<Option<Vec<u8>>, Error> {
        Ok(self
            .conn
            .prepare_cached("SELECT did_doc FROM account WHERE id = ?1")?
            .query_row([account.id], |row| row.get(0))
            .optional()?
            .flatten())
    }

    /// Sets the account's handle and DID document. The document is canonical
    /// DRISL; the handle is stored lowercase. Checking that the two belong to
    /// the account is for the caller.
    ///
    /// An `#identity` event goes on the firehose with them, so that relays
    /// and app views look the account up again instead of keeping what
    /// they had.
    ///
    /// For a DID that is not in the PLC directory the document is also what the store goes by
    /// from then on when it says whether the account's identity is still here.
    pub fn set_identity(
        &self,
        did: &str,
        handle: Option<&str>,
        did_doc: &[u8],
        now_micros: u64,
    ) -> Result<(), Error> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        power::open_for_writes(&tx)?;
        identity_in(&tx, did, handle, did_doc, now_micros)?;
        // A document is no evidence against the operations of one that is.
        let known = chain::known(&tx, did)?.chain;
        if known.is_some_and(|chain| chain.links().is_empty()) {
            chain::names(&tx, did, did_doc)?;
        }
        tx.commit()?;
        self.announce();
        Ok(())
    }

    /// Up to `limit` accounts in order of DID, starting just past `after`.
    pub fn accounts_page(&self, after: Option<&str>, limit: usize) -> Result<Vec<Account>, Error> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, did, commit_cid, rev, data_cid, handle FROM account
             WHERE did > ?1 AND status IS NOT 'deleted' ORDER BY did LIMIT ?2",
        )?;
        // No DID is the empty string, so it stands for the place before the
        // first.
        let mut rows = stmt.query((after.unwrap_or_default(), limit))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(account_row(row)?);
        }
        Ok(out)
    }

    /// The DID of every account in the store, in order.
    pub fn account_dids(&self) -> Result<Vec<String>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT did FROM account WHERE status IS NOT 'deleted' ORDER BY did")?;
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
    /// are visited, and fewer if `each` returns `false`, which stops the
    /// listing after that record. Returns how many were visited.
    pub fn list_records(
        &self,
        account: &Account,
        collection: &str,
        after: Option<&str>,
        reverse: bool,
        limit: usize,
        mut each: impl FnMut(&str, &Cid, &[u8]) -> bool,
    ) -> Result<usize, Error> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = self
            .conn
            .prepare_cached(list_sql(after.is_some(), reverse))?;
        // With no starting key the third parameter is unused; an empty key
        // sorts before every real one and keeps the two cases the same shape.
        let mut rows = stmt.query((account.id, collection, after.unwrap_or_default(), limit))?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let rkey = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
            let cid = cid_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?;
            count += 1;
            if !each(
                rkey,
                &cid,
                row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?,
            ) {
                break;
            }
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

    /// How many tree nodes and records the store holds of one account.
    pub fn counts_of(&self, account: &Account) -> Result<(u64, u64), Error> {
        let counts: (i64, i64) = self
            .conn
            .prepare_cached(
                "SELECT (SELECT count(*) FROM node WHERE account = ?1),
                        (SELECT count(*) FROM record WHERE account = ?1)",
            )?
            .query_row([account.id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok((counts.0.unsigned_abs(), counts.1.unsigned_abs()))
    }
}

/// Sets an account's handle and DID document in the caller's transaction.
fn identity_in(
    tx: &rusqlite::Transaction,
    did: &str,
    handle: Option<&str>,
    did_doc: &[u8],
    now_micros: u64,
) -> Result<(), Error> {
    let handle = handle.map(str::to_ascii_lowercase);
    if let Some(handle) = &handle {
        let holder: Option<String> = tx
            .query_row(
                "SELECT did FROM account WHERE handle = ?1",
                [handle],
                |row| row.get(0),
            )
            .optional()?;
        if holder.is_some_and(|holder| holder != did) {
            return Err(Error::HandleTaken(handle.clone()));
        }
    }
    let changed = tx.execute(
        "UPDATE account SET handle = ?2, did_doc = ?3
         WHERE did = ?1 AND status IS NOT 'deleted'",
        (did, &handle, did_doc),
    )?;
    if changed == 0 {
        return Err(Error::NoSuchAccount);
    }
    let id: i64 = tx.query_row("SELECT id FROM account WHERE did = ?1", [did], |row| {
        row.get(0)
    })?;
    write::append_event(
        tx,
        id,
        now_micros,
        &solarpds_repo::Event::Identity {
            did,
            handle: handle.as_deref(),
        },
    )?;
    Ok(())
}

/// The query behind [`Store::list_records`].
///
/// There is one for each case, written so that the starting key is a plain
/// bound on the primary key. A single query that tested "no starting key, or
/// a key past it" would read the collection from its start on every page.
fn list_sql(from_key: bool, reverse: bool) -> &'static str {
    match (from_key, reverse) {
        (false, false) => {
            "SELECT rkey, cid, bytes FROM record
             WHERE account = ?1 AND collection = ?2 AND ?3 = ?3
             ORDER BY rkey ASC LIMIT ?4"
        }
        (false, true) => {
            "SELECT rkey, cid, bytes FROM record
             WHERE account = ?1 AND collection = ?2 AND ?3 = ?3
             ORDER BY rkey DESC LIMIT ?4"
        }
        (true, false) => {
            "SELECT rkey, cid, bytes FROM record
             WHERE account = ?1 AND collection = ?2 AND rkey > ?3
             ORDER BY rkey ASC LIMIT ?4"
        }
        (true, true) => {
            "SELECT rkey, cid, bytes FROM record
             WHERE account = ?1 AND collection = ?2 AND rkey < ?3
             ORDER BY rkey DESC LIMIT ?4"
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Each way of listing records must reach its first row through the
    /// primary key, bounded by the starting key when there is one. A plan
    /// that only bounds the collection reads every record before the page it
    /// was asked for.
    #[test]
    fn listing_is_bounded_by_the_starting_key() {
        let conn = Connection::open_in_memory().unwrap();
        schema::prepare(&conn, true).unwrap();
        for reverse in [false, true] {
            for from_key in [false, true] {
                let plan: String = conn
                    .query_row(
                        &format!("EXPLAIN QUERY PLAN {}", list_sql(from_key, reverse)),
                        (1, "c", "k", 10),
                        |row| row.get(3),
                    )
                    .unwrap();
                assert!(
                    plan.starts_with("SEARCH record USING PRIMARY KEY"),
                    "{plan}"
                );
                assert!(plan.contains("account=? AND collection=?"), "{plan}");
                let bound = if reverse { "rkey<?" } else { "rkey>?" };
                assert_eq!(
                    plan.contains(bound),
                    from_key,
                    "reverse {reverse}, from a key {from_key}: {plan}"
                );
            }
        }
    }

    #[test]
    fn revisions_round_trip_and_the_last_one_is_refused() {
        for text in [
            "2222222222222",
            "3jzfcijpj2z2a",
            "bzzzzzzzzzy22",
            "bzzzzzzzzzyzz",
        ] {
            let rev = Tid::parse(text).unwrap();
            let stored = rev_value(rev).unwrap_or_else(|| panic!("{text} should be storable"));
            assert_eq!(rev_column(stored).unwrap(), rev);
        }
        // The last microsecond there is, with any clock identifier, and
        // anything with the top bit set.
        for text in [
            "bzzzzzzzzzz22",
            "bzzzzzzzzzzzz",
            "c222222222222",
            "jzzzzzzzzzzzz",
        ] {
            assert!(rev_value(Tid::parse(text).unwrap()).is_none(), "{text}");
        }
        assert!(rev_column(-1).is_err());
    }
}
