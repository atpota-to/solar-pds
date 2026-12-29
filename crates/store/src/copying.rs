//! A copy of the store in another folder, made while a server runs on it and writes are open.
//!
//! The store's file is copied by SQLite's `VACUUM INTO`, on a connection of its own: it reads
//! the store as it was at one moment, and whoever writes meanwhile goes on writing. What has
//! been deleted is not in the copy, not even in pages that are not in use. Then the files of
//! the blobs that the copy names and that are not there yet are brought, each of which is
//! checked against its name on the way. Only then does the new file take the place of the one
//! from before, and what that alone had need of goes. So the folder has a whole copy at any
//! moment, however this is cut off, but for the first time.
//!
//! The copy is asleep, as one is that was made by hand after `wind-down`: nobody writes in it
//! before `wake` has seen that the clock is right.
//!
//! What is in the way is never written over: only a copy of this very store is, which has the
//! same secret by the name of [`ID`] and is asleep.
//!
//! A folder of blobs is called by a hash in the copy, and not by the DID. That has colons, of
//! which FAT and exFAT take none, and most sticks have one of those. Where such a copy is put to
//! use, the folders get their names back as the store is opened: see [`name_folders`].

use crate::blob::{folder_name, hashed_name};
use crate::delete::folder_goes;
use crate::power::PowerState;
use crate::{Error, Store, blob, cid_column, row, schema};
use rusqlite::{Connection, InterruptHandle, OpenFlags, OptionalExtension};
use solarpds_drisl::{Cid, CidHasher, Codec};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The name of the secret by which a store knows its copies.
const ID: &str = "copies";

/// How much memory each of the two files gets for its pages, in KiB.
const CACHE_KIB: i64 = 512;

/// What a file is called that a blob is being copied to.
const COMING: &str = ".incoming-copy";

/// What came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyMade {
    /// The file of the copy.
    pub path: PathBuf,
    /// How large that is, in bytes.
    pub bytes: u64,
    /// How many files of blobs were brought. Those that were there already are not counted.
    pub files: u64,
    /// The files here that are not what their names say, or cannot be read. A copy that has
    /// such a one from before keeps it.
    pub damaged: Vec<PathBuf>,
    /// Whether the copy is on the same file system as the store, and lost along with it.
    pub is_beside: bool,
    /// Whether others on this machine can read the copy, as where the file system keeps no
    /// modes.
    pub is_open: bool,
}

/// What copies of a store are made with: see [`Store::copies`].
#[derive(Clone)]
pub struct Copies {
    /// By which a copy is known.
    id: [u8; 32],
    /// The path that the store was opened by, whole.
    path: PathBuf,
    /// The store's file, wherever a link to it leads.
    store: PathBuf,
    /// Where its blobs are.
    blobs: PathBuf,
}

impl std::fmt::Debug for Copies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Copies").field(&self.path).finish()
    }
}

/// A copy that is about to be made: see [`Copies::begin`].
#[derive(Debug)]
pub struct Copying {
    from: Connection,
    of: Copies,
    /// The file that the copy is to be.
    to: PathBuf,
    stop: Arc<Stop>,
}

/// What ends the making of a copy before it is done.
pub struct Stop {
    is_so: AtomicBool,
    statement: InterruptHandle,
}

impl std::fmt::Debug for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Stop").field(&self.is_so).finish()
    }
}

impl Stop {
    /// Has it end, which takes a moment. The copy from before stays as it is.
    pub fn stop(&self) {
        self.is_so.store(true, Ordering::SeqCst);
        self.statement.interrupt();
    }

    /// Refuses to go on once it is to end.
    fn check(&self) -> Result<(), Error> {
        match self.is_so.load(Ordering::SeqCst) {
            true => Err(Error::CopyStopped),
            false => Ok(()),
        }
    }
}

/// A path with this behind it.
fn with(path: &Path, more: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(more);
    name.into()
}

/// What is refused about a folder for copies, in words.
fn refused(why: String) -> Error {
    Error::BadFolder(why)
}

/// Whether two paths are on one file system, and whether others can read the first.
#[cfg(unix)]
fn seen(copy: &fs::Metadata, store: &Path) -> std::io::Result<(bool, bool)> {
    use std::os::unix::fs::MetadataExt;
    Ok((
        copy.dev() == fs::metadata(store)?.dev(),
        copy.mode() & 0o077 != 0,
    ))
}

/// Whether two paths lead to one file.
#[cfg(unix)]
fn is_same(one: &Path, other: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let is = |path| fs::metadata(path).map(|meta| (meta.dev(), meta.ino()));
    is(one).is_ok_and(|one| is(other).is_ok_and(|other| one == other))
}

#[cfg(not(unix))]
fn is_same(one: &Path, other: &Path) -> bool {
    one.canonicalize()
        .is_ok_and(|one| other.canonicalize().is_ok_and(|other| one == other))
}

#[cfg(not(unix))]
fn seen(_: &fs::Metadata, _: &Path) -> std::io::Result<(bool, bool)> {
    Ok((false, false))
}

/// Opens a file that only its owner can read, to be written. What is in it stays for now.
fn private(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Makes sure that what became of the names in a folder is on the disk. Some file systems do
/// not do that for folders, and nothing better can be done there.
fn sync_folder(folder: &Path) {
    let _ = File::open(folder).and_then(|folder| folder.sync_all());
}

/// Whether this copy names a blob of an account.
fn names(copy: &Connection, account: i64, cid: &Cid) -> Result<bool, Error> {
    Ok(copy
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM blob WHERE account = ?1 AND cid = ?2)")?
        .query_row((account, cid.as_bytes().as_slice()), |row| row.get(0))?)
}

/// What became of the file of a blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Brought {
    /// It was brought.
    New,
    /// The copy has it, or it went since the copy was begun, with the record that named it.
    Nothing,
    /// It is not what its name says, or cannot be read.
    Damaged,
}

impl Copying {
    /// What ends this, for whoever is to do that from elsewhere.
    pub fn stop(&self) -> Arc<Stop> {
        self.stop.clone()
    }

    /// Makes the copy. It takes as long as it takes to read and write all of the store, and
    /// what has come of blobs since the copy before.
    ///
    /// `now_micros` is what the copy is said to be from.
    pub fn run(self, now_micros: u64) -> Result<CopyMade, Error> {
        let since = i64::try_from(now_micros).map_err(|_| Error::Corrupt("a time out of range"))?;
        self.of.made_at(&self.to)?;
        let partial = with(&self.to, ".partial");
        // It is held for as long as this takes, and nobody else makes one here meanwhile. SQLite
        // has locks of another kind on the file.
        let held = private(&partial)?;
        if !crate::LONE && held.try_lock().is_err() {
            return Err(refused(format!(
                "another copy is being made in {} at this moment",
                partial.parent().unwrap_or(&partial).display()
            )));
        }
        let made = self.copy(&held, &partial, since);
        if made.is_err() {
            let _ = fs::remove_file(&partial);
            let _ = fs::remove_file(with(&partial, "-journal"));
        }
        made.map_err(|why| match why {
            // Whatever it was at.
            _ if self.stop.check().is_err() => Error::CopyStopped,
            why => why,
        })
    }

    fn copy(&self, held: &File, partial: &Path, since: i64) -> Result<CopyMade, Error> {
        // One that was cut off may have left a journal, which would be taken for this one's.
        let _ = fs::remove_file(with(partial, "-journal"));
        held.set_len(0)?;
        blob::give(held, &self.of.store);
        let name = partial.to_str().ok_or(Error::Path)?;
        self.stop.check()?;
        self.from.execute("VACUUM INTO ?1", [name])?;

        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let copy = Connection::open_with_flags(partial, flags)?;
        settings(&copy)?;
        // It is nobody's copy before it is done, and is made anew if this is cut off.
        copy.pragma_update_and_check(None, "journal_mode", "MEMORY", |_| Ok(()))?;
        copy.execute(
            "INSERT INTO power (id, state, since) VALUES (1, ?1, ?2)
             ON CONFLICT (id) DO UPDATE SET state = ?1, since = ?2, retry_after = NULL, boot = NULL",
            (PowerState::Asleep.name(), since),
        )?;

        let blobs = with(&self.to, ".blobs");
        self.is_apart(&blobs)?;
        let (files, damaged) = self.bring(&copy, &blobs)?;
        self.stop.check()?;
        held.sync_all()?;
        fs::rename(partial, &self.to)?;
        if let Some(folder) = self.to.parent() {
            sync_folder(folder);
        }
        // It counts from here on. What is left over goes the next time, if it does not now.
        let _ = self.tidy(&copy, &blobs);
        let meta = held.metadata()?;
        let (is_beside, is_open) = seen(&meta, &self.of.store)?;
        Ok(CopyMade {
            path: self.to.clone(),
            bytes: meta.len(),
            files,
            damaged,
            is_beside,
            is_open,
        })
    }

    /// Refuses a folder for the copy's blobs that is the store's own, by whatever way: what the
    /// copy has no need of goes from there.
    fn is_apart(&self, blobs: &Path) -> Result<(), Error> {
        let real = |path: &Path| path.canonicalize().ok();
        match (real(blobs), real(&self.of.blobs)) {
            (Some(copy), Some(own)) if copy.starts_with(&own) || own.starts_with(&copy) => {
                Err(refused(format!(
                    "{} leads to where the store has its own files",
                    blobs.display()
                )))
            }
            _ => Ok(()),
        }
    }

    /// Brings the files of the blobs that the copy names: how many, and which could not be.
    fn bring(&self, copy: &Connection, blobs: &Path) -> Result<(u64, Vec<PathBuf>), Error> {
        let (mut files, mut damaged) = (0, Vec::new());
        // Not on the stack.
        let mut room = vec![0; 64 * 1024];
        let mut all = copy.prepare(
            "SELECT a.did, b.cid, b.size FROM blob b JOIN account a ON a.id = b.account
             ORDER BY b.account, b.cid",
        )?;
        let mut rows = all.query([])?;
        let mut folder: Option<(String, PathBuf, PathBuf)> = None;
        while let Some(row) = rows.next()? {
            self.stop.check()?;
            let did: String = row.get(0)?;
            let cid = cid_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?;
            let size = u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0);
            if folder.as_ref().is_none_or(|(of, ..)| *of != did) {
                blob::make_dir(blobs, &self.of.store)?;
                let to = blobs.join(hashed_name(&did));
                blob::make_dir(&to, &self.of.store)?;
                let from = self.of.blobs.join(folder_name(&did));
                folder = Some((did, from, to));
            }
            if let Some((_, from, to)) = &folder {
                let from = from.join(cid.to_string());
                match self.bring_one(&from, to, (&cid, size), &mut room)? {
                    Brought::New => files += 1,
                    Brought::Nothing => {}
                    Brought::Damaged => damaged.push(from),
                }
            }
        }
        if let Some((.., to)) = &folder {
            sync_folder(to);
        }
        Ok((files, damaged))
    }

    /// Brings one of them into this folder, unless it is there.
    fn bring_one(
        &self,
        from: &Path,
        folder: &Path,
        (cid, size): (&Cid, u64),
        room: &mut [u8],
    ) -> Result<Brought, Error> {
        let to = folder.join(cid.to_string());
        if fs::metadata(&to).is_ok_and(|there| there.len() == size) {
            return Ok(Brought::Nothing);
        }
        let mut file = match File::open(from) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Brought::Nothing),
            Err(_) => return Ok(Brought::Damaged),
        };
        let coming = folder.join(COMING);
        let mut new = private(&coming)?;
        new.set_len(0)?;
        let mut hasher = CidHasher::new();
        loop {
            self.stop.check()?;
            let some = match file.read(room) {
                Ok(0) => break,
                Ok(some) => room.get(..some).unwrap_or_default(),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Ok(Brought::Damaged),
            };
            hasher.update(some);
            new.write_all(some)?;
        }
        if hasher.finish(Codec::Raw) != *cid {
            return Ok(Brought::Damaged);
        }
        new.sync_all()?;
        blob::give(&new, &self.of.store);
        fs::rename(&coming, &to)?;
        Ok(Brought::New)
    }

    /// Takes away what the copy has no need of any more.
    fn tidy(&self, copy: &Connection, blobs: &Path) -> Result<(), Error> {
        let mut accounts = copy.prepare("SELECT id, did FROM account")?;
        let accounts: Vec<(i64, String)> = accounts
            .query_map([], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?
            .map(|row| row.map(|(id, did)| (id, hashed_name(&did))))
            .collect::<Result<_, _>>()?;
        for folder in fs::read_dir(blobs)? {
            let folder = folder?;
            let name = folder.file_name();
            let Some(name) = name.to_str().filter(|name| name.starts_with("did-")) else {
                continue;
            };
            let Some((account, _)) = accounts.iter().find(|(_, of)| of == name) else {
                folder_goes(&folder.path())?;
                continue;
            };
            for file in fs::read_dir(folder.path())? {
                self.stop.check()?;
                let file = file?;
                let name = file.file_name();
                let name = name.to_str().unwrap_or_default();
                let is_over = match Cid::parse(name) {
                    Ok(cid) => !names(copy, *account, &cid)?,
                    Err(_) => name == COMING,
                };
                if is_over {
                    fs::remove_file(file.path())?;
                }
            }
            // One that has nothing in it any more.
            let _ = fs::remove_dir(folder.path());
        }
        Ok(())
    }
}

/// What the connections of a copy need, of what a store has: see `schema::prepare`.
fn settings(conn: &Connection) -> Result<(), Error> {
    conn.busy_timeout(schema::WAIT)?;
    conn.pragma_update(None, "cache_size", -CACHE_KIB)?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "temp_store", "FILE")?;
    Ok(())
}

/// Gives the folders of blobs in `root` that are called by a hash the names of their DIDs, if
/// they came with a copy. Those of a DID that is too long for a name are called so for good. If
/// there is a folder by the right name as well, both are left as they are.
///
/// For whoever opens the store. If there is nothing to do it costs one look at the names in
/// `root`.
pub(crate) fn name_folders(conn: &Connection, root: &Path) -> Result<(), Error> {
    let Ok(folders) = fs::read_dir(root) else {
        return Ok(());
    };
    let mut hashed: Vec<OsString> = folders
        .filter_map(|folder| Some(folder.ok()?.file_name()))
        .filter(|name| name.as_encoded_bytes().starts_with(b"did-"))
        .collect();
    if hashed.is_empty() {
        return Ok(());
    }
    let mut dids = conn.prepare("SELECT did FROM account")?;
    let mut dids = dids.query([])?;
    while let Some(row) = dids.next()? {
        let did: String = row.get(0)?;
        let (from, to) = (hashed_name(&did), folder_name(&did));
        if let Some(at) = hashed.iter().position(|name| *name == *from)
            && from != to
        {
            hashed.swap_remove(at);
            let to = root.join(to);
            if fs::symlink_metadata(&to).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                fs::rename(root.join(from), to)?;
            }
        }
    }
    Ok(())
}

impl Store {
    /// What copies of this store are made with. It goes on being so with the store free, and
    /// asks nothing of the folder that they go to, which may be slow to answer.
    pub fn copies(&self) -> Result<Copies, Error> {
        Ok(Copies {
            id: self.secret(ID)?,
            path: self.path().to_owned(),
            store: self.path().canonicalize()?,
            blobs: self.blob_root(),
        })
    }
}

impl Copies {
    /// When the copy in this folder was made, in microseconds since 1970, if there is one that
    /// [`Copying::run`] has made of this store.
    pub fn made(&self, folder: &Path) -> Result<Option<u64>, Error> {
        let name = self.path.file_name().ok_or(Error::Path)?;
        self.made_at(&folder.join(name))
    }

    /// Whether the folder is on the same file system as the store. `false` where that is not to
    /// be known.
    pub fn is_beside(&self, folder: &Path) -> bool {
        let folder = fs::metadata(folder);
        folder.is_ok_and(|folder| seen(&folder, &self.store).is_ok_and(|(beside, _)| beside))
    }

    /// Gets ready to copy the store into this folder, which has to be there: a file by the name
    /// of the store's own, and one beside it for the blobs, in the place of those that this has
    /// made there before.
    ///
    /// Refused if the folder is the store's own, or if there is something else by that name in it.
    pub fn begin(&self, folder: &Path) -> Result<Copying, Error> {
        let at = |why: std::io::Error| refused(format!("{}: {why}", folder.display()));
        let real = folder.canonicalize().map_err(at)?;
        if !fs::metadata(&real).map_err(at)?.is_dir() {
            return Err(refused(format!("{} is not a folder", folder.display())));
        }
        // By the name that it is given by, which is what it is to be called again one day.
        let name = self.path.file_name().ok_or(Error::Path)?;
        let blobs = self.blobs.canonicalize();
        let blobs = blobs.unwrap_or_else(|_| self.blobs.clone());
        let beside = |path: &Path| path.parent().and_then(|folder| folder.canonicalize().ok());
        let is_own = [&self.path, &self.store, &blobs]
            .into_iter()
            .any(|own| beside(own).as_ref() == Some(&real))
            || real.starts_with(&blobs);
        if is_own {
            return Err(refused(format!(
                "{} is where the store is: a copy goes into another folder, and best on another \
                 disk",
                folder.display()
            )));
        }
        let to = real.join(name);
        self.made_at(&to)?;
        // Not by a way that opens the file for a look when this fails: that would take the locks
        // away that the rest of this program has on it.
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let from = Connection::open_with_flags(&self.store, flags)?;
        settings(&from)?;
        let stop = Arc::new(Stop {
            is_so: AtomicBool::new(false),
            statement: from.get_interrupt_handle(),
        });
        Ok(Copying {
            from,
            of: self.clone(),
            to,
            stop,
        })
    }

    /// The same for the path of the file. `None` if there is nothing. Anything else than a copy of
    /// this store is refused.
    ///
    /// A store that is in use is always in write-ahead mode, which its first bytes say, and a copy
    /// never is. So one is known without being opened as a database, which could make files beside
    /// it or wait for whoever has it.
    fn made_at(&self, path: &Path) -> Result<Option<u64>, Error> {
        let not_ours = || {
            refused(format!(
                "{} is there, and it is no copy of this store that was made by this. It is left as it \
                 is: give another folder, or move it away",
                path.display()
            ))
        };
        // Closing it again would take the locks away that this program has on it.
        if is_same(path, &self.store) {
            return Err(refused(format!("{} is the store itself", path.display())));
        }
        let mut begins = [0; 20];
        match File::open(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(mut file) => match file.metadata()?.is_file() {
                true => file.read_exact(&mut begins).map_err(|_| not_ours())?,
                false => return Err(not_ours()),
            },
        }
        if !begins.starts_with(b"SQLite format 3\0") || !begins.ends_with(&[1, 1]) {
            return Err(not_ours());
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let copy = Connection::open_with_flags(path, flags)?;
        let read = || -> Result<Option<u64>, Error> {
            if row::value(&copy, ID)?.as_deref() != Some(&self.id) {
                return Ok(None);
            }
            let since: Option<i64> = copy
                .prepare("SELECT since FROM power WHERE id = 1 AND state = 'asleep'")?
                .query_row([], |row| row.get(0))
                .optional()?;
            Ok(since.and_then(|since| u64::try_from(since).ok()))
        };
        match read() {
            Ok(Some(since)) => Ok(Some(since)),
            // One that is broken as well: somebody has to look at it.
            Ok(None) | Err(_) => Err(not_ours()),
        }
    }
}
