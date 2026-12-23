//! A repo in a space as an archive, for whoever may read it and for a move.

use super::{SpaceHead, read};
use crate::{Account, Error, Store, import, rev_value, schema, session};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use solarpds_space::{Commit, star};
use solarpds_syntax::{Did, SpaceRef};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};

/// How much of an archive is put together before it is written, in bytes. One
/// record more may be on top of that.
const PIECE: usize = 32 * 1024;

/// The records of a repo in the order an archive has them in: that of their
/// paths' bytes, which is how the column compares.
const RECORDS_SQL: &str = "SELECT path, bytes FROM space_record WHERE repo = ?1 ORDER BY path";

impl Store {
    /// Another connection to this same store, for something that takes long, as
    /// writing a large repo out or taking one in: it is done in a thread of its
    /// own while others go on with this one. What opening a store tidies is not
    /// tidied again.
    pub fn another(&self) -> Result<Store, Error> {
        let conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        schema::prepare(&conn, false)?;
        Ok(Store {
            conn,
            path: self.path.clone(),
            cache_kib: schema::CACHE_KIB,
            told: super::Told::default(),
            listening: super::Listening::default(),
            revoked: super::Revoked::default(),
        })
    }

    /// A new file beside the store, for an archive on its way in or out. It can
    /// be read and written, and has no name by the time it is given out: what is
    /// in it is gone once it is closed, however that comes about, and nothing
    /// else can open it.
    ///
    /// It is on the disk the store is on, which is where there is room for what
    /// the store takes in, if there is any.
    pub fn scratch(&self) -> Result<File, Error> {
        let prefix = import::staging_prefix(&self.path).ok_or(Error::Path)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        loop {
            // If this is cut short between the two, the next opening of the store
            // clears away what has such a name.
            let name = u64::from_le_bytes(session::random::<8>()?);
            let path = self.path.with_file_name(format!("{prefix}-{name:016x}"));
            let file = match options.open(&path) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                other => other?,
            };
            return match fs::remove_file(&path) {
                // Another process has just opened the store.
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
                _ => Ok(file),
            };
        }
    }

    /// Writes a whole repo in a space as an archive, and says how many bytes
    /// it came to. `meta` is the archive's first part, which says whose repo it
    /// is and at which revision: [`solarpds_space::Commit::star_meta`].
    ///
    /// All of it is read in one transaction, and no more of it is held than one
    /// record and a few KiB. The repo has to stand at `head` still, or this
    /// is [`Error::Changed`] and nothing is written. One that is written to all
    /// the time is best read inside a [`Store::snapshot`] that the head is
    /// asked for in as well: this then reads in that.
    ///
    /// `out` is best a file, and not a slow reader: while this goes on, the
    /// store's log cannot be emptied. A large repo is written over a connection
    /// of its own, from [`Store::another`], so that nobody else waits for it.
    pub fn space_archive(
        &self,
        head: &SpaceHead,
        meta: &[u8],
        out: &mut dyn Write,
    ) -> Result<u64, Error> {
        if !self.conn.is_autocommit() {
            return self.write_archive(head, meta, out);
        }
        let tx = self.conn.unchecked_transaction()?;
        let written = self.write_archive(head, meta, out)?;
        tx.commit()?;
        Ok(written)
    }

    /// Writes an account's repo in a space as an archive as it stands now, and
    /// gives the head it is of; `None`, and nothing written, if there is no such
    /// repo. For a move, or for whoever keeps the store: all else as
    /// [`Store::space_archive`].
    pub fn space_export_repo(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        out: &mut dyn Write,
    ) -> Result<Option<SpaceHead>, Error> {
        let repo = Did::new(&account.did).map_err(|_| Error::Corrupt("an account's DID"))?;
        self.snapshot(|_| {
            let Some(head) = self.space_head(account, space)? else {
                return Ok(None);
            };
            let commit = Commit {
                repo,
                space,
                rev: head.rev,
                data: head.data,
            };
            self.write_archive(&head, &commit.star_meta(), out)?;
            Ok(Some(head))
        })
    }

    /// The same as [`Store::space_archive`], in a transaction that is there
    /// already.
    fn write_archive(
        &self,
        head: &SpaceHead,
        meta: &[u8],
        out: &mut dyn Write,
    ) -> Result<u64, Error> {
        let now: Option<(i64, i64)> = self
            .conn
            .prepare_cached("SELECT rows, rev FROM space_repo WHERE id = ?1")?
            .query_row([head.repo], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        if now != rev_value(head.rev).map(|rev| (head.rows, rev)) {
            return Err(Error::Changed);
        }
        let mut written = 0;
        let mut piece = Vec::with_capacity(PIECE);
        star::head(meta, &mut piece);
        let mut stmt = self.conn.prepare_cached(RECORDS_SQL)?;
        let mut rows = stmt.query([head.rows])?;
        while let Some(row) = rows.next()? {
            let bytes = row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
            star::pair(read::text_at(row, 0)?.as_bytes(), bytes, &mut piece);
            if piece.len() >= PIECE {
                out.write_all(&piece)?;
                written += piece.len() as u64;
                piece.clear();
            }
        }
        star::end(&mut piece);
        out.write_all(&piece)?;
        Ok(written + piece.len() as u64)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A sort would have to hold the whole repo, or put it on the disk once
    /// more.
    #[test]
    fn an_archive_is_read_in_its_order_without_being_sorted() {
        let conn = Connection::open_in_memory().unwrap();
        schema::prepare(&conn, true).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        super::super::schema::ensure(&tx).unwrap();
        let plan: Vec<String> = tx
            .prepare(&format!("EXPLAIN QUERY PLAN {RECORDS_SQL}"))
            .unwrap()
            .query_map([1], |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(plan.len(), 1, "{plan:?}");
        assert!(
            plan.iter().all(|step| step.starts_with("SEARCH")),
            "{plan:?}"
        );
    }
}
