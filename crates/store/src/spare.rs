//! Room for when the disk is full.
//!
//! Whoever ends or takes something away on a full disk needs a little of it for
//! that: the store can only write down what it is to forget. So an app that had
//! filled the disk could not be signed out, because it had filled the disk.
//!
//! The server keeps a file of [`SPARE_BYTES`] beside the store, `<store>.spare`,
//! with nothing in it. A command that ends something, and finds the disk full, gives
//! the file up and tries once more, with the write lock already in its hands, so
//! that nothing else that writes in the store has the room first. The next start of
//! the server makes the file anew, once there is room.
//!
//! Only what the owner does from the command line may use it. An app can ask the
//! server to end a session as well, and would have the room for the asking.

use crate::{Error, Store, session};
use rusqlite::{Transaction, TransactionBehavior};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

/// How large the file is. What a command writes is some tens of KB. But the
/// write-ahead log, which could not be folded back, is 4 MiB by then and one or two
/// commits more, of up to 5 MB each, and `wind-down` moves all of it into the
/// store's own file before it can let go of it.
pub const SPARE_BYTES: u64 = 16 * 1024 * 1024;

/// How the file begins, by which it is known, so it stays as it is. Somebody may have a
/// file of their own by this name, a copy of the store for one, and it is not taken for
/// this one.
const HEAD: &[u8] = b"This file is kept by solarpds for the room it takes. If the disk is \
full, `solarpds` gives it up to revoke an app password, sign apps out, or wind down, and \
`solarpds serve` makes it anew at its next start. There is nothing in it.\n";

/// Whether the room may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Spare {
    /// Not by whoever has the store open.
    #[default]
    Kept,
    /// It may, by whatever ends something.
    ForThis,
    /// It was.
    GivenUp,
}

/// Where the file is: beside the store's own, wherever a link to that leads, since
/// it is for room on that disk.
fn beside(store: &Path) -> PathBuf {
    let mut name = fs::canonicalize(store)
        .unwrap_or_else(|_| store.to_owned())
        .into_os_string();
    name.push(".spare");
    name.into()
}

/// How long the file is, if it is one of ours. One that was cut short is, as where the
/// power went, and so is an empty one.
fn ours(path: &Path) -> std::io::Result<Option<u64>> {
    // By its name first: to open a pipe is to wait for whoever writes in it.
    let meta = fs::symlink_metadata(path)?;
    let mut begins = Vec::new();
    if meta.is_file() {
        let most = u64::try_from(HEAD.len()).unwrap_or(u64::MAX);
        File::open(path)?.take(most).read_to_end(&mut begins)?;
    }
    Ok((meta.is_file() && HEAD.starts_with(&begins)).then_some(meta.len()))
}

/// Gives the room up. Says whether there was any.
fn give_up(store: &Path) -> bool {
    let path = beside(store);
    matches!(ours(&path), Ok(Some(1..))) && fs::remove_file(&path).is_ok()
}

/// Makes the file, or none if there is no room for all of it.
fn make(path: &Path, store: &Path) -> Result<(), Error> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    crate::blob::give(&file, store);
    let filled = fill(&mut file);
    if filled.is_err() {
        let _ = fs::remove_file(path);
    }
    filled
}

/// Writes all that is in the file. It is random, since some file systems keep what
/// repeats itself in less room.
fn fill(file: &mut File) -> Result<(), Error> {
    file.write_all(HEAD)?;
    let mut left = SPARE_BYTES.saturating_sub(file.metadata()?.len());
    // Not on the stack, which a server keeps as deep as it has ever been.
    let mut bytes = vec![0; 256 * 1024];
    while left > 0 {
        session::fill_random(&mut bytes)?;
        let most = usize::try_from(left).unwrap_or(usize::MAX);
        let next = bytes.get(..most).unwrap_or(&bytes);
        file.write_all(next)?;
        left = left.saturating_sub(next.len() as u64);
    }
    Ok(())
}

impl Store {
    /// Opens the store as [`Store::open_existing`] does, for a command that ends or
    /// takes something away: if the disk is full, the room that is kept for that is
    /// given up for it. Whether it was is [`Store::spare_given_up`].
    pub fn open_to_end(path: &Path) -> Result<Store, Error> {
        let (store, spare) = match Store::open_existing(path) {
            // Opening makes a file beside the store if nobody has it open.
            Err(e) if e.is_full() && give_up(path) => (Store::open_existing(path)?, Spare::GivenUp),
            opened => (opened?, Spare::ForThis),
        };
        store.spare.set(spare);
        Ok(store)
    }

    /// Whether the room that is kept for a full disk was given up by what was done
    /// here.
    pub fn spare_given_up(&self) -> bool {
        self.spare.get() == Spare::GivenUp
    }

    /// Sees that there is a file with [`SPARE_BYTES`] of room beside the store, for a
    /// server at its start. `false` if something else has its name, which is left as it
    /// is. On a disk without that much room there is none after this, nor a part of one.
    pub fn keep_spare(&self) -> Result<bool, Error> {
        let path = beside(&self.path);
        match ours(&path) {
            Ok(None) => return Ok(false),
            Ok(Some(SPARE_BYTES)) => return Ok(true),
            Ok(Some(_)) => fs::remove_file(&path)?,
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        make(&path, &self.path).map(|()| true)
    }

    /// Does something that ends or takes away, in one transaction. If the disk is full
    /// it is done once more with the room that is kept for that, if whoever has the store
    /// open may use it.
    pub(crate) fn ending<T: Default>(
        &self,
        work: impl Fn(&Transaction<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut given = T::default();
        self.end(&mut |tx| {
            given = work(tx)?;
            Ok(())
        })?;
        Ok(given)
    }

    /// [`Store::ending`], but for what the work gives back: once in the program, and not
    /// once for each thing that is ended.
    fn end(
        &self,
        work: &mut dyn FnMut(&Transaction<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut run = |with_spare: bool| {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            if with_spare {
                self.use_spare();
            }
            work(&tx)?;
            Ok(tx.commit()?)
        };
        match run(false) {
            Err(e) if self.may_spare(&e) => run(true),
            done => done,
        }
    }

    /// Gives the room up.
    pub(crate) fn use_spare(&self) {
        if give_up(&self.path) {
            self.spare.set(Spare::GivenUp);
        }
    }

    /// Whether this went wrong for want of room, and there may be some to give up.
    pub(crate) fn may_spare(&self, e: &Error) -> bool {
        e.is_full() && self.spare.get() == Spare::ForThis
    }
}
