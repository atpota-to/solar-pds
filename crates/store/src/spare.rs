//! Room for when the disk is full.
//!
//! Whoever ends or takes something away on a full disk needs a little of it for
//! that: the store can only write down what it is to forget. So an app that had
//! filled the disk could not be signed out, because it had filled the disk.
//!
//! The server keeps a file of [`SPARE_BYTES`] beside the store, `<store>.spare`,
//! with nothing in it. A command that ends something, and finds the disk full, makes
//! the file shorter by a [`STEP`] and tries once more, with the write lock already in
//! its hands, so that nothing else that writes in the store has the room first. An
//! upload that is on its way does not write in the store and can take it all the same.
//! So it goes on like this until it is done or nothing is left. What it leaves is for
//! the next command: whoever has one app to end may have two. The next start of the
//! server fills the file up, once there is room.
//!
//! Only what the owner does from the command line may use it. An app can ask the
//! server to end a session as well, and would have the room for the asking.
//!
//! A command that brings an account here from somewhere else has as much again to itself
//! while it does that ([`Store::some_room`]). What it takes in can be larger than the disk,
//! and whoever else lives here is to have room left after it.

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

/// How much of it is given up at once. It is far more than a command writes, so that all
/// but `wind-down` need one, and there are eight.
const STEP: u64 = 2 * 1024 * 1024;

/// How the file begins, by which it is known, so it stays as it is. Somebody may have a
/// file of their own by this name, a copy of the store for one, and it is not taken for
/// this one.
const HEAD: &[u8] = b"This file is kept by solarpds for the room it takes. If the disk is \
full, `solarpds` gives it up bit by bit to revoke an app password, sign apps out, or wind \
down, and `solarpds serve` fills it up at its next start. There is nothing in it.\n";

/// Whether the room may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Spare {
    /// Not by whoever has the store open.
    #[default]
    Kept,
    /// It may, by whatever ends something.
    ForThis,
    /// Some of it was, and more may be.
    Used,
}

/// Where the file is: beside the store's own, wherever a link to that leads, since
/// it is for room on that disk.
pub(crate) fn beside(store: &Path) -> PathBuf {
    let mut name = fs::canonicalize(store)
        .unwrap_or_else(|_| store.to_owned())
        .into_os_string();
    name.push(".spare");
    name.into()
}

/// The file and how long it is, if it is one of ours. One that was cut short is, as where
/// the power went, and so is an empty one.
fn ours(path: &Path) -> std::io::Result<Option<(File, u64)>> {
    // By its name first: to open a pipe is to wait for whoever writes in it.
    if !fs::symlink_metadata(path)?.is_file() {
        return Ok(None);
    }
    let file = OpenOptions::new().read(true).append(true).open(path)?;
    let mut begins = Vec::new();
    let most = u64::try_from(HEAD.len()).unwrap_or(u64::MAX);
    (&file).take(most).read_to_end(&mut begins)?;
    let bytes = file.metadata()?.len();
    Ok(HEAD.starts_with(&begins).then_some((file, bytes)))
}

/// Gives up a [`STEP`] of the room, or what is left of it. Says whether there was any.
/// Where nobody can run a command, the server's program does this by itself at its start.
pub fn give_up(store: &Path) -> bool {
    let path = beside(store);
    let Ok(Some((file, bytes @ 1..))) = ours(&path) else {
        return false;
    };
    let left = bytes.saturating_sub(STEP);
    // A file system may want room for the one and not for the other.
    (left > 0 && file.set_len(left).is_ok()) || fs::remove_file(&path).is_ok()
}

/// Fills the file up from what it has. It is random, since some file systems keep what
/// repeats itself in less room.
fn fill(file: &mut File, has: u64) -> Result<(), Error> {
    let has = usize::try_from(has).unwrap_or(usize::MAX);
    file.write_all(HEAD.get(has..).unwrap_or_default())?;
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
    /// A file with [`SPARE_BYTES`] of room that has no name ([`Store::scratch`]), for whoever
    /// takes in what another server sends, for as long as that takes. If the disk fills up
    /// then, so much of it is free again once this is let go of, and if there is not even that
    /// much to begin with, this is refused.
    pub fn some_room(&self) -> Result<File, Error> {
        let mut file = self.scratch()?;
        fill(&mut file, 0)?;
        Ok(file)
    }

    /// Opens the store as [`Store::open_existing`] does, for a command that ends or
    /// takes something away: if the disk is full, some of the room that is kept for that
    /// is given up for it. How much is left of it then is [`Store::spare_left`].
    pub fn open_to_end(path: &Path) -> Result<Store, Error> {
        let mut spare = Spare::ForThis;
        loop {
            match Store::open_existing(path) {
                // Opening makes a file beside the store if nobody has it open.
                Err(e) if e.is_full() && give_up(path) => spare = Spare::Used,
                opened => {
                    let store = opened?;
                    store.spare.set(spare);
                    return Ok(store);
                }
            }
        }
    }

    /// How many bytes are left of the room that is kept for a full disk, if some of it
    /// was given up by what was done here.
    pub fn spare_left(&self) -> Option<u64> {
        let left = || fs::metadata(beside(&self.path)).map_or(0, |meta| meta.len());
        (self.spare.get() == Spare::Used).then(left)
    }

    /// Sees that there is a file with [`SPARE_BYTES`] of room beside the store, for a
    /// server at its start. `false` if something else has its name, which is left as it
    /// is. On a disk without that much room it is as it was after this: not there, or as
    /// much as commands have left of it.
    pub fn keep_spare(&self) -> Result<bool, Error> {
        let path = beside(&self.path);
        let (mut file, had) = match ours(&path) {
            Ok(None) => return Ok(false),
            Ok(Some((_, SPARE_BYTES..))) => return Ok(true),
            Ok(Some(ours)) => ours,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let mut options = OpenOptions::new();
                options.append(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                let file = options.open(&path)?;
                self.give(&file);
                (file, 0)
            }
            Err(e) => return Err(e.into()),
        };
        let filled = fill(&mut file, had);
        if filled.is_err() && (had == 0 || file.set_len(had).is_err()) {
            let _ = fs::remove_file(&path);
        }
        filled.map(|()| true)
    }

    /// Does something that ends or takes away, in one transaction. If the disk is full
    /// it is done once more with some of the room that is kept for that, as often as there
    /// is any, if whoever has the store open may use it.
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
        let mut full = None;
        loop {
            let begun = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate);
            let tx = match begun.map_err(Error::from) {
                Err(e) if self.use_spare(&e) => continue,
                begun => begun?,
            };
            // Now that nobody else can write in the store.
            if let Some(full) = full.take()
                && !self.use_spare(&full)
            {
                return Err(full);
            }
            match work(&tx).and_then(|()| Ok(tx.commit()?)) {
                Err(e) if e.is_full() => full = Some(e),
                done => return done,
            }
        }
    }

    /// Gives some of the room up, if this went wrong for want of it, whoever has the store
    /// open may use it, and there is any left. If so, the same can be tried again.
    pub(crate) fn use_spare(&self, why: &Error) -> bool {
        let is_used = why.is_full() && self.spare.get() != Spare::Kept && give_up(&self.path);
        if is_used {
            self.spare.set(Spare::Used);
        }
        is_used
    }
}
