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
//! What is in the way is never written over: only a copy that this very store has made is, and
//! that is asleep. The store has a secret by the name of [`ID`], and its copies have it too. But so
//! does a card that was copied whole and put aside, and a store that an older copy was put back
//! as, and either must not take the place of a copy that is newer than it. So the store also keeps
//! when each of its copies was made, by the name of [`MADE`], and one from any other time is not
//! its own.
//!
//! A folder of blobs is called by a hash in the copy, and not by the DID. That has colons, of
//! which FAT and exFAT take none, and most sticks have one of those. Where such a copy is put to
//! use, the folders get their names back as the store is opened: see [`name_folders`].

use crate::blob::{folder_name, hashed_name, name_of_hash, not_led_away, still_named};
use crate::delete::folder_goes;
use crate::power::PowerState;
use crate::{Error, Store, blob, cid_column, row, schema};
use rusqlite::{
    Connection, InterruptHandle, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use solarpds_drisl::{Cid, CidHasher, Codec};
use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The name of the secret by which a store knows its copies.
const ID: &str = "copies";

/// The name of the row that has when the store's copies were made, the newest last: eight bytes
/// for each, as microseconds since 1970.
const MADE: &str = "copies made";

/// Of how many copies that is kept: of a year and more at one an hour, and of 27 at one a day. A
/// stick that comes out of a drawer after more than that is not known any more.
const MOST_MADE: usize = 10_000;

/// How much memory each of the two files gets for its pages, in KiB.
const CACHE_KIB: i64 = 512;

/// What a file is called that a blob is being copied to.
const COMING: &str = ".incoming-copy";

/// What the name begins with of an empty file among the blobs of a first copy that is not done yet.
const MARK: &str = "begun-";

/// What came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyMade {
    /// The file of the copy.
    pub path: PathBuf,
    /// How large that is, in bytes.
    pub bytes: u64,
    /// How many files of blobs were brought. Those that were there already are not counted.
    pub files: u64,
    /// The files that the copy did not have yet, and that are not here although they should be,
    /// are not what their names say or cannot be read. One that the copy has from before is not
    /// looked at here.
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
    /// When those were made that this store knows of: see [`MADE`].
    made: Vec<u8>,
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

/// Opens a database that nobody writes, without a lock or a file beside it.
fn unwritten(path: &Path) -> Result<Connection, Error> {
    let mut uri = String::from("file:");
    for part in path
        .to_str()
        .ok_or(Error::Path)?
        .split_inclusive(['%', '?', '#'])
    {
        let rest = part.trim_end_matches(['%', '?', '#']);
        uri.push_str(rest);
        for byte in part.bytes().skip(rest.len()) {
            uri.push_str(&format!("%{byte:02x}"));
        }
    }
    uri.push_str("?immutable=1");
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    Ok(Connection::open_with_flags(uri, flags)?)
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

/// Makes a file that only its owner can read. What a copy that was cut off has left by that name
/// goes first, and so does a link that somebody has put there: root may be running this, in a
/// folder that is not root's.
fn private(path: &Path) -> std::io::Result<File> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Makes sure that what became of the names in a folder is on the disk. Some file systems do
/// not do that for folders, and nothing better can be done there.
fn sync_folder(folder: &Path) {
    let _ = File::open(folder).and_then(|folder| folder.sync_all());
}

/// Holds a folder for as long as a copy is made in it, so that nobody else makes one there
/// meanwhile. Not a file: the one that is written gets another name, and on a network share the
/// locks that SQLite takes on it would wait for this one.
fn hold(folder: &Path) -> Result<Option<File>, Error> {
    if crate::LONE || cfg!(not(unix)) {
        return Ok(None);
    }
    let held = File::open(folder)?;
    match held.try_lock() {
        Err(TryLockError::WouldBlock) => Err(refused(format!(
            "another copy is being made in {} at this moment",
            folder.display()
        ))),
        // A file system without locks: what is made is looked at again before it counts.
        _ => Ok(Some(held)),
    }
}

/// Whether there is nothing by this name, nor a link.
fn is_none(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// The [marks](Copies::mark) in a folder of blobs, whosever they are.
fn marks(blobs: &Path) -> impl Iterator<Item = OsString> {
    fs::read_dir(blobs)
        .into_iter()
        .flatten()
        .filter_map(|file| Some(file.ok()?.file_name()))
        .filter(|name| name.as_encoded_bytes().starts_with(MARK.as_bytes()))
}

/// Has the blobs in one folder be in another, which may be there already and have some of them.
/// What is in both stays in both.
fn into_one(from: &Path, to: &Path) -> std::io::Result<()> {
    if from == to || is_none(from) {
        return Ok(());
    }
    if is_none(to) {
        return fs::rename(from, to);
    }
    if fs::symlink_metadata(from)?.is_dir() {
        for file in fs::read_dir(from)? {
            let name = file?.file_name();
            let is_blob = name.to_str().is_some_and(|name| Cid::parse(name).is_ok());
            if is_blob && is_none(&to.join(&name)) {
                fs::rename(from.join(&name), to.join(&name))?;
            }
        }
        let _ = fs::remove_dir(from);
    }
    Ok(())
}

/// Tells `each` of all that there is in a folder of blobs and that a database has no need of:
/// files, and whole folders of accounts that it does not have.
fn left_over(
    conn: &Connection,
    blobs: &Path,
    each: &mut dyn FnMut(&Path, bool) -> Result<(), Error>,
) -> Result<(), Error> {
    let folders = match fs::read_dir(blobs) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        folders => folders?,
    };
    let mut accounts = conn.prepare("SELECT id, did FROM account")?;
    let accounts: Vec<(i64, [String; 2])> = accounts
        .query_map([], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?
        .map(|row| row.map(|(id, did)| (id, [hashed_name(&did), folder_name(&did)])))
        .collect::<Result<_, _>>()?;
    for folder in folders {
        let folder = folder?;
        let name = folder.file_name();
        let Some(name) = name.to_str().filter(|name| name.starts_with("did")) else {
            continue;
        };
        let whose = accounts
            .iter()
            .find(|(_, of)| of.iter().any(|of| of == name));
        let Some((account, _)) = whose else {
            each(&folder.path(), true)?;
            continue;
        };
        for file in fs::read_dir(folder.path())? {
            let file = file?;
            let name = file.file_name();
            let name = name.to_str().unwrap_or_default();
            let is_over = match Cid::parse(name) {
                Ok(cid) => !names(conn, *account, &cid)?,
                Err(_) => name == COMING,
            };
            if is_over {
                each(&file.path(), false)?;
            }
        }
    }
    Ok(())
}

/// Whether this copy names a blob of an account.
fn names(copy: &Connection, account: i64, cid: &Cid) -> Result<bool, Error> {
    Ok(copy
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM blob WHERE account = ?1 AND cid = ?2)")?
        .query_row((account, cid.as_bytes().as_slice()), |row| row.get(0))?)
}

/// Whether the store has a blob now, and something that it is for. One without that may be on its
/// way out, with its file gone and its row still there.
fn is_missed(store: &Connection, account: i64, cid: &Cid) -> Result<bool, Error> {
    Ok(store
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM blob WHERE account = ?1 AND cid = ?2)
                AND (EXISTS (SELECT 1 FROM record_blob WHERE account = ?1 AND cid = ?2)
                     OR EXISTS (SELECT 1 FROM blob_hold WHERE account = ?1 AND cid = ?2))",
        )?
        .query_row((account, cid.as_bytes().as_slice()), |row| row.get(0))?)
}

/// What became of the file of a blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Brought {
    /// It was brought.
    New,
    /// The copy has it.
    Nothing,
    /// There is no such file here. It may have gone since the copy was begun, with the record that
    /// named it.
    Gone,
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
    pub fn run(mut self, now_micros: u64) -> Result<CopyMade, Error> {
        i64::try_from(now_micros).map_err(|_| Error::Corrupt("a time out of range"))?;
        let folder = self.to.parent().ok_or(Error::Path)?;
        // For as long as this takes.
        let _held = hold(folder)?;
        // Another program may have made one here since.
        self.of.made = row::value(&self.from, MADE)?.unwrap_or_default();
        let blobs = with(&self.to, ".blobs");
        self.is_apart(&blobs)?;
        if self.of.made_at(&self.to)?.is_none() && !self.of.has_begun(&blobs) {
            self.is_free(&blobs)?;
        }
        let partial = with(&self.to, ".partial");
        let file = private(&partial)
            .map_err(|why| refused(format!("{} cannot be made: {why}", partial.display())))?;
        let is_known = Cell::new(false);
        let made = self.copy((&file, &partial), &blobs, now_micros, &is_known);
        if made.is_err() {
            let _ = fs::remove_file(&partial);
            let _ = fs::remove_file(with(&partial, "-journal"));
            // There is none from then. A store that is about to sleep is left alone, and so is
            // what is known of one that may be in its place: a share can lose the answer.
            if !is_known.get() && self.stop.check().is_ok() {
                let _ = self.note(now_micros, false);
            }
        }
        made.map_err(|why| match why {
            // Whatever it was at.
            _ if self.stop.check().is_err() => Error::CopyStopped,
            why => why,
        })
    }

    /// Keeps in the store that a copy is made at this time, or that none was after all.
    fn note(&self, at: u64, is_made: bool) -> Result<(), Error> {
        // One into another folder may be noted at the same moment.
        let write = Transaction::new_unchecked(&self.from, TransactionBehavior::Immediate)?;
        let mut made = row::value(&write, MADE)?.unwrap_or_default();
        let found = made.chunks_exact(8).position(|one| one == at.to_be_bytes());
        match (found, is_made) {
            (None, true) => {
                made.extend_from_slice(&at.to_be_bytes());
                let over = made.len().saturating_sub(MOST_MADE * 8);
                made.drain(..over);
            }
            // Of two of one moment the other may be there.
            (Some(found), false) if !self.of.has_made(at) => {
                made.drain(found * 8..(found + 1) * 8);
            }
            _ => return Ok(()),
        }
        row::put_value(&write, MADE, &made)?;
        Ok(write.commit()?)
    }

    /// `is_known` is set once something may be there that goes by this time: the mark of a first
    /// one, or the new one in the place of the one before.
    fn copy(
        &self,
        (held, partial): (&File, &Path),
        blobs: &Path,
        now: u64,
        is_known: &Cell<bool>,
    ) -> Result<CopyMade, Error> {
        // One that was cut off may have left a journal, which would be taken for this one's.
        let _ = fs::remove_file(with(partial, "-journal"));
        blob::give(held, &self.of.store);
        self.stop.check()?;
        // Before the copy is made, so that it knows of itself, and of those before it.
        let since = match (self.note(now, true), self.of.last_made()) {
            (Ok(()), _) => now,
            // The disk is full or takes no writes any more, say, which is when a copy is wanted
            // most. It passes for the one before, or the next would be refused.
            (Err(why), Some(last)) if !why.is_busy() => last,
            (Err(why), _) => return Err(why),
        };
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
            (PowerState::Asleep.name(), i64::try_from(since).unwrap_or(i64::MAX)),
        )?;

        // One that goes by the time of another is not to be told from it.
        let mark = (since == now).then(|| self.of.mark(now));
        let (files, damaged) = self.bring(&copy, blobs, mark, is_known)?;
        self.stop.check()?;
        held.sync_all()?;
        if !still_named(held, partial) {
            return Err(refused(format!(
                "somebody else has put another file in the place of {}",
                partial.display()
            )));
        }
        let meta = held.metadata()?;
        let (is_beside, is_open) = seen(&meta, &self.of.store)?;
        is_known.set(true);
        fs::rename(partial, &self.to)?;
        if let Some(folder) = self.to.parent() {
            sync_folder(folder);
        }
        // It counts from here on. What is left over goes the next time, if it does not now. The
        // marks have to be gone for good before the stick is: also another store's, which had
        // nothing here yet.
        for mark in marks(blobs) {
            let _ = fs::remove_file(blobs.join(mark));
        }
        let _ = self.tidy(&copy, blobs);
        sync_folder(blobs);
        Ok(CopyMade {
            path: self.to.clone(),
            bytes: meta.len(),
            files,
            damaged,
            is_beside,
            is_open,
        })
    }

    /// Refuses a folder for the copy's blobs that is the store's own, by whatever way, and one
    /// with links in it, as another program leaves them that copies links as they are: what the
    /// copy has no need of goes from there.
    fn is_apart(&self, blobs: &Path) -> Result<(), Error> {
        for folder in fs::read_dir(blobs).into_iter().flatten() {
            let folder = folder?;
            if folder.file_type()?.is_symlink() {
                return Err(refused(format!(
                    "{} is a link, and may lead to where the store has its own files. A copy has \
                     none: take it away",
                    folder.path().display()
                )));
            }
        }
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

    /// Refuses a folder for the first copy's blobs that has others in it: those of another
    /// store's copy, whose file somebody has moved away. What the copy has no need of goes from
    /// there. Those of a first copy of this store that was cut off are known by its
    /// [mark](Copies::mark).
    fn is_free(&self, blobs: &Path) -> Result<(), Error> {
        left_over(&self.from, blobs, &mut |path, is_folder| {
            let is_blob = |name: &OsString| name.to_str().is_some_and(|n| Cid::parse(n).is_ok());
            let has_some = match is_folder {
                true => fs::read_dir(path)?
                    .filter_map(Result::ok)
                    .any(|file| is_blob(&file.file_name())),
                false => path
                    .file_name()
                    .is_some_and(|name| is_blob(&name.to_owned())),
            };
            match has_some {
                true => Err(refused(format!(
                    "{} has pictures or videos in it that are not this store's, as those of \
                     another copy. They are left as they are: give another folder, or move that \
                     one away",
                    blobs.display()
                ))),
                false => Ok(()),
            }
        })
    }

    /// Brings the files of the blobs that the copy names: how many, and which could not be. A first
    /// copy gets this `mark` before.
    fn bring(
        &self,
        copy: &Connection,
        blobs: &Path,
        mark: Option<String>,
        is_known: &Cell<bool>,
    ) -> Result<(u64, Vec<PathBuf>), Error> {
        let (mut files, mut damaged) = (0, Vec::new());
        // Not on the stack.
        let mut room = vec![0; 64 * 1024];
        let mut all = copy.prepare(
            "SELECT a.did, b.cid, b.size, a.id FROM blob b JOIN account a ON a.id = b.account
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
                if let Some((.., done)) = &folder {
                    sync_folder(done);
                }
                blob::make_dir(blobs, &self.of.store)?;
                not_led_away(blobs, &self.of.store)?;
                if folder.is_none() && is_none(&self.to) {
                    if let Some(mark) = &mark {
                        // Whether it is there may not be to be seen when this fails: the stick is
                        // gone then, and comes back.
                        is_known.set(true);
                        private(&blobs.join(mark))?;
                        sync_folder(blobs);
                    }
                    // Of what comes now, nobody knows who knows only of those.
                    let is_new =
                        |name: &OsString| mark.as_ref().is_some_and(|mark| name == &**mark);
                    for old in marks(blobs).filter(|name| !is_new(name)) {
                        fs::remove_file(blobs.join(old))?;
                    }
                    sync_folder(blobs);
                }
                let to = blobs.join(hashed_name(&did));
                // Whoever has looked into the copy where it is has given it this name.
                into_one(&blobs.join(folder_name(&did)), &to)?;
                blob::make_dir(&to, &self.of.store)?;
                not_led_away(&to, &self.of.store)?;
                let from = self.of.blobs.join(folder_name(&did));
                folder = Some((did, from, to));
            }
            if let Some((_, from, to)) = &folder {
                let from = from.join(cid.to_string());
                match self.bring_one(&from, to, (&cid, size), &mut room)? {
                    Brought::New => files += 1,
                    Brought::Gone if !is_missed(&self.from, row.get(3)?, &cid)? => {}
                    Brought::Gone => damaged.push(from),
                    Brought::Nothing => {}
                    Brought::Damaged => damaged.push(from),
                }
            }
        }
        if let Some((.., to)) = &folder {
            sync_folder(to);
            sync_folder(blobs);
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
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Brought::Gone),
            Err(_) => return Ok(Brought::Damaged),
        };
        let coming = folder.join(COMING);
        let mut new = private(&coming)?;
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
        left_over(copy, blobs, &mut |path, is_folder| {
            self.stop.check()?;
            match is_folder {
                true => folder_goes(path)?,
                false => fs::remove_file(path)?,
            }
            Ok(())
        })?;
        for folder in fs::read_dir(blobs)? {
            let folder = folder?;
            if folder.file_name().as_encoded_bytes().starts_with(b"did") {
                // Only one that has nothing in it any more can go.
                let _ = fs::remove_dir(folder.path());
            }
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
/// there is a folder by the right name as well, it gets what it does not have.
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
        let from = hashed_name(&did);
        if let Some(at) = hashed.iter().position(|name| *name == *from) {
            hashed.swap_remove(at);
            into_one(&root.join(from), &root.join(folder_name(&did)))?;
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
            made: row::value(&self.conn, MADE)?.unwrap_or_default(),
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

    /// Whether the folder is on the same file system as the store, or as the root of all folders,
    /// as one is that a disk is to be mounted on and is not. `false` where that is not to be known.
    pub fn is_on_own_disk(&self, folder: &Path) -> bool {
        let Ok(folder) = fs::metadata(folder) else {
            return false;
        };
        let is_with = |path| seen(&folder, path).is_ok_and(|(beside, _)| beside);
        is_with(&self.store) || is_with(Path::new("/"))
    }

    /// The name of an empty file among the blobs of a first copy that is not done yet, and that
    /// was begun at this time.
    fn mark(&self, at: u64) -> String {
        format!("{}-{at}", name_of_hash(MARK, &self.id))
    }

    /// Whether all that is in this folder of blobs is known to be of a first copy of this store that
    /// was cut off. Not if this is the store as it was before that, from an older copy or on a spare
    /// card: what was brought may be nowhere else by now.
    fn has_begun(&self, blobs: &Path) -> bool {
        let is_known = |mark: OsString| {
            let at = mark.to_str().and_then(|mark| mark.rsplit_once('-'));
            let at = at.and_then(|(_, at)| at.parse().ok());
            at.is_some_and(|at| self.has_made(at) && mark == *self.mark(at))
        };
        let mut marks = marks(blobs).peekable();
        marks.peek().is_some() && marks.all(is_known)
    }

    /// Whether this store knows of a copy that it has made at this time.
    fn has_made(&self, at: u64) -> bool {
        self.made.chunks_exact(8).any(|one| one == at.to_be_bytes())
    }

    /// When the last was made that it knows of.
    fn last_made(&self) -> Option<u64> {
        let last = self.made.last_chunk::<8>();
        last.map(|last| u64::from_be_bytes(*last))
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
        // Not by a way that opens the file for a look when this fails: that would take the locks
        // away that the rest of this program has on it.
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let from = Connection::open_with_flags(&self.store, flags)?;
        settings(&from)?;
        let mut of = self.clone();
        of.made = row::value(&from, MADE)?.unwrap_or_default();
        of.made_at(&to)?;
        let stop = Arc::new(Stop {
            is_so: AtomicBool::new(false),
            statement: from.get_interrupt_handle(),
        });
        Ok(Copying { from, of, to, stop })
    }

    /// The same for the path of the file. `None` if there is nothing. Anything else than a copy of
    /// this store is refused.
    ///
    /// It is read as a file that nobody writes, so that no lock is waited for and no file is made
    /// beside it. If there is one beside it that a store has while it is in use, that is looked at
    /// by somebody first: SQLite would take it for the new copy's.
    fn made_at(&self, path: &Path) -> Result<Option<u64>, Error> {
        let blobs = with(path, ".blobs");
        let away = format!(
            "It is left as it is: give another folder, or move {} away with the -wal, -shm or \
             -journal file that it may have, since they belong together, and {} with it",
            path.display(),
            blobs.display()
        );
        let not_ours = || {
            refused(format!(
                "{} is there, and it is no copy of this store that was made by this. {away}",
                path.display()
            ))
        };
        // Closing it again would take the locks away that this program has on it.
        if is_same(path, &self.store) {
            return Err(refused(format!("{} is the store itself", path.display())));
        }
        for more in ["-wal", "-journal"] {
            let beside = with(path, more);
            if !is_none(&beside) {
                return Err(refused(format!(
                    "{} is there, which a store has while it is in use. {away}",
                    beside.display()
                )));
            }
        }
        let mut begins = [0; 16];
        match File::open(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(mut file) => match file.metadata()?.is_file() {
                true => file.read_exact(&mut begins).map_err(|_| not_ours())?,
                false => return Err(not_ours()),
            },
        }
        if begins != *b"SQLite format 3\0" {
            return Err(not_ours());
        }
        let copy = unwritten(path)?;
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
            Ok(Some(since)) if self.has_made(since) => Ok(Some(since)),
            Ok(Some(_)) => Err(refused(format!(
                "{} is a copy of this store that it does not know of. So it may be newer than what \
                 is here, as where an older copy or a spare card was put to use: then it is the one \
                 to put back. {away}",
                path.display()
            ))),
            // One that is broken as well: somebody has to look at it.
            Ok(None) | Err(_) => Err(not_ours()),
        }
    }
}
