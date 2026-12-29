//! Deleting an account: all that the store has of it goes, but for its row.
//!
//! First comes one transaction. After it nobody is signed in to the account, its keys, its
//! handle, its document and what is kept of its identity are gone, it is not the owner of
//! the box, its repo is empty, and relays are to be told that it was deleted. What it had besides goes a little at a time,
//! so that no transaction is as large as an account and others get in between. That can be
//! cut off anywhere and gone on with. Until it is done the row `going:<did>` of `secret`
//! says so.
//!
//! The row in `account` stays for good, with the status `deleted`. Were it to go, the next
//! account to be made would get its number. For whoever asks for an account it is as if
//! there were none, and if the DID comes here again it gets the same row.
//!
//! What there is to clear is found by the schema: every row with the account's number, and
//! every row with the number of a space of its own. So a table that is added later is
//! cleared as well.

use crate::operation::{Before, Here};
use crate::row::{self, Row};
use crate::space;
use crate::write::{CLOCK_ID, append_event, signed};
use crate::{Error, Store, cid_column, rev_column};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, ToSql, Transaction, params_from_iter};
use solarpds_drisl::Cid;
use solarpds_repo::{Event, empty_tree};
use solarpds_syntax::Tid;
use std::cell::Cell;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, Instant};

/// The status that a deleted account has, as `#account` events name it. Statements say it as
/// it is.
const DELETED: &str = "deleted";

/// The kind of the row that says that something of an account is still to go.
const GOING: &str = "going:";

/// How many rows of one table go at a time.
const FEW: i64 = 50;

/// How long a transaction goes on taking rows away.
const PART: Duration = Duration::from_millis(100);

/// The rows with the number of an account.
const OF_ACCOUNT: &str = "account = ?1";

/// The rows with the number of a space whose authority the DID is. The space has no host by
/// then. What others have in it goes by their own account's number and is not among them.
const OF_ITS_SPACES: &str = "space IN (SELECT id FROM space WHERE host IS NULL
    AND uri > 'at:space/' || ?1 || '/' AND uri < 'at:space/' || ?1 || '0')";

/// Refuses while something of an account that was deleted is still to go, for whatever makes
/// one for the same DID. Whoever does has called [`Store::clear_deleted`] before.
pub(crate) fn refuse(conn: &Connection, did: &str) -> Result<(), Error> {
    match row::value(conn, &[GOING, did].concat())? {
        Some(_) => Err(Error::Moved),
        None => Ok(()),
    }
}

/// The tables whose rows go a few at a time, and which of them: by the account's number, or
/// else by a space's. The four that are left out here have more to them than their rows.
fn tables(conn: &Connection) -> Result<Vec<(String, bool)>, Error> {
    let mut found = conn.prepare_cached(
        "SELECT t.name, max(c.name = 'account')
         FROM sqlite_schema t JOIN pragma_table_info(t.name) c
         WHERE t.type = 'table' AND (c.name = 'account' OR c.name = 'space' AND c.type = 'INTEGER')
           AND t.name NOT IN ('event', 'blob', 'space_repo', 'space_spare')
         GROUP BY t.name",
    )?;
    let tables = found.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(tables.collect::<Result<_, _>>()?)
}

/// Takes a few rows of a table away, of those that `which` says of `who`. Says whether there
/// were any.
///
/// Each goes by its key: told to delete all that are among a few, SQLite looks at every row
/// there is.
fn few(tx: &Transaction<'_>, table: &str, which: &str, who: &dyn ToSql) -> Result<bool, Error> {
    let (key, marks): (String, String) = tx
        .prepare_cached(
            "SELECT group_concat(name), group_concat('?') FROM pragma_table_info(?1) WHERE pk > 0",
        )?
        .query_row([table], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut found = tx.prepare_cached(&format!(
        "SELECT {key} FROM {table} WHERE {which} LIMIT {FEW}"
    ))?;
    let columns = found.column_count();
    let rows: Vec<Vec<Value>> = found
        .query_map([who], |row| (0..columns).map(|at| row.get(at)).collect())?
        .collect::<Result<_, _>>()?;
    let mut delete =
        tx.prepare_cached(&format!("DELETE FROM {table} WHERE ({key}) = ({marks})"))?;
    for row in &rows {
        delete.execute(params_from_iter(row))?;
    }
    Ok(!rows.is_empty())
}

/// Takes a few of the account's events away, of those after `after`, and moves that on. The
/// last stays: it says that the account was deleted.
///
/// Nobody missed anything by that who reads on from before them, so what is noted of the
/// events that were trimmed stays as it was.
fn events_go(tx: &Transaction<'_>, account: i64, after: &Cell<i64>) -> Result<bool, Error> {
    let events: Vec<i64> = tx
        .prepare_cached(
            "SELECT seq FROM event WHERE account = ?1 AND seq > ?2
               AND seq < (SELECT max(seq) FROM event WHERE account = ?1)
             ORDER BY seq LIMIT ?3",
        )?
        .query_map((account, after.get(), FEW), |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let Some(last) = events.last() else {
        return Ok(false);
    };
    let trimmed: Option<i64> = tx
        .prepare_cached("SELECT seq FROM sqlite_sequence WHERE name = 'event_trimmed'")?
        .query_row([], |row| row.get(0))
        .optional()?;
    let mut delete = tx.prepare_cached("DELETE FROM event WHERE seq = ?1")?;
    for event in &events {
        delete.execute([event])?;
    }
    tx.prepare_cached("UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'event_trimmed'")?
        .execute([trimmed])?;
    after.set(*last);
    Ok(true)
}

/// Removes a file, if it is there.
fn remove(file: &Path) -> Result<(), Error> {
    match fs::remove_file(file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Removes what is left in the folder of an account's blobs: what an upload or a command
/// that was cut short left behind. Then the folder goes, unless somebody has put something
/// of their own in it. Of a link that leads to it only the link goes.
pub(crate) fn folder_goes(folder: &Path) -> Result<(), Error> {
    let files = match fs::read_dir(folder) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        files => files?,
    };
    for file in files {
        let file = file?;
        let is_ours = |name: &str| name.starts_with(".incoming-") || Cid::parse(name).is_ok();
        if file.file_name().to_str().is_some_and(is_ours) {
            remove(&file.path())?;
        }
    }
    let _ = fs::remove_dir(folder).or_else(|_| fs::remove_file(folder));
    Ok(())
}

impl Store {
    /// Deletes an account that is not active here, so that nobody can sign in to it or read
    /// it from then on, and relays are told. [`Store::clear_deleted`] does the rest.
    ///
    /// Refused if anything of the account changed since `before` ([`Error::Moved`]), if it is
    /// active ([`Error::StillActive`]), while a door is open for it ([`Error::DoorOpen`]),
    /// while writes are closed, and while an operation is on its way ([`Error::OnItsWay`]),
    /// unless `forget` says that nothing is to be known of that any more: whoever has it can
    /// still send it. Whether the DID still names the account here is for the caller.
    pub fn delete_account(
        &self,
        before: &Before,
        forget: bool,
        now_micros: u64,
    ) -> Result<(), Error> {
        self.wiping(&mut || {
            self.ending(|tx| {
                crate::power::open_for_writes(tx)?;
                let now = before.is_as_it_was(tx)?;
                let id = now.id.ok_or(Error::NoSuchAccount)?;
                if now.account == Here::Active {
                    return Err(Error::StillActive);
                }
                crate::door::refuse(tx, &now.did, now_micros)?;
                if !forget {
                    crate::operation::refuse(tx, &now.did)?;
                }
                delete_in(tx, id, &now.did, now_micros)
            })
        })?;
        self.empty_log();
        self.announce();
        Ok(())
    }

    /// Takes away what is still there of accounts that were deleted, if there is anything,
    /// in many short transactions. One that is cut off has done what it did, and the next
    /// goes on. Refused while writes are closed.
    pub fn clear_deleted(&self) -> Result<(), Error> {
        for (did, is_going) in self.deleted_accounts()? {
            if is_going {
                self.wiping(&mut || self.clear(&did))?;
                self.empty_log();
            }
        }
        Ok(())
    }

    /// The DIDs whose accounts were deleted here, in order, and whether something of each is
    /// still to go.
    pub fn deleted_accounts(&self) -> Result<Vec<(String, bool)>, Error> {
        let mut found = self.conn.prepare_cached(
            "SELECT did, EXISTS (SELECT 1 FROM secret WHERE name = ?1 || did)
             FROM account WHERE status = 'deleted' ORDER BY did",
        )?;
        let deleted = found.query_map([GOING], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(deleted.collect::<Result<_, _>>()?)
    }

    /// Does something with every page that is let go of written over with zeros. That is not
    /// so by itself, since it costs a write for each.
    fn wiping(&self, work: &mut dyn FnMut() -> Result<(), Error>) -> Result<(), Error> {
        self.conn.pragma_update(None, "secure_delete", "ON")?;
        let done = work();
        self.conn.pragma_update(None, "secure_delete", "FAST")?;
        done
    }

    /// Takes all away that there is of an account that was deleted.
    fn clear(&self, did: &str) -> Result<(), Error> {
        let after = Cell::new(0);
        loop {
            let began = Cell::new(Instant::now());
            let is_more = self.ending(|tx| {
                // From the beginning if this is run once more, on a full disk.
                began.set(Instant::now());
                after.set(0);
                crate::power::open_for_writes(tx)?;
                let id: Option<i64> = tx
                    .prepare_cached("SELECT id FROM account WHERE did = ?1 AND status = 'deleted'")?
                    .query_row([did], |row| row.get(0))
                    .optional()?;
                // Another program may have been as quick.
                let Some(id) = id else { return Ok(false) };
                while self.some_go(tx, id, did, &after)? {
                    if began.get().elapsed() >= PART {
                        return Ok(true);
                    }
                }
                folder_goes(&self.blob_dir_of(did))?;
                Row::remove(tx, GOING, did)?;
                Ok(false)
            })?;
            if !is_more {
                return Ok(());
            }
            space::let_others_in(began.get().elapsed());
        }
    }

    /// Takes a little away of what an account had. Says whether there was anything.
    fn some_go(
        &self,
        tx: &Transaction<'_>,
        id: i64,
        did: &str,
        after: &Cell<i64>,
    ) -> Result<bool, Error> {
        if space::rows_go(tx, id, FEW)? {
            return Ok(true);
        }
        for (table, by_account) in tables(tx)? {
            let (which, who): (_, &dyn ToSql) = if by_account {
                (OF_ACCOUNT, &id)
            } else {
                (OF_ITS_SPACES, &did)
            };
            if few(tx, &table, which, who)? {
                return Ok(true);
            }
        }
        // Nothing holds a blob any more by now.
        Ok(self.blobs_go(tx, id, did)?
            || events_go(tx, id, after)?
            || space::own_spaces_go(tx, did)?)
    }

    /// Takes a few blobs away, each file before its row: a row without a file is found again.
    fn blobs_go(&self, tx: &Transaction<'_>, account: i64, did: &str) -> Result<bool, Error> {
        let mut found =
            tx.prepare_cached("SELECT cid FROM blob WHERE account = ?1 ORDER BY cid LIMIT ?2")?;
        let mut rows = found.query((account, FEW))?;
        let mut cids = Vec::new();
        while let Some(row) = rows.next()? {
            cids.push(cid_column(
                row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?,
            )?);
        }
        let folder = self.blob_dir_of(did);
        let mut delete = tx.prepare_cached("DELETE FROM blob WHERE account = ?1 AND cid = ?2")?;
        for cid in &cids {
            remove(&folder.join(cid.to_string()))?;
            delete.execute((account, cid.as_bytes().as_slice()))?;
        }
        Ok(!cids.is_empty())
    }
}

/// The first step, in the caller's transaction: after it the account is nobody's.
fn delete_in(tx: &Transaction<'_>, id: i64, did: &str, now_micros: u64) -> Result<(), Error> {
    crate::oauth::end_sign_ins(tx, id)?;
    space::leave_all(tx, id)?;
    tx.execute("DELETE FROM account_key WHERE account = ?1", [id])?;
    // Nobody is the owner of the box then, until somebody else is named.
    tx.execute("DELETE FROM box_owner WHERE account = ?1", [id])?;
    // Whatever kind it is of: the door, what holds writes back, what is known of the DID,
    // keys that wait and an operation that is on its way.
    tx.execute(
        "DELETE FROM secret WHERE substr(name, instr(name, ':') + 1) = ?1",
        [did],
    )?;
    tx.execute(
        "DELETE FROM oauth_challenge WHERE challenge > ?1 || ' ' AND challenge < ?1 || '!'",
        [did],
    )?;
    row::put_value(tx, &[GOING, did].concat(), &[])?;
    let had: i64 = tx.query_row("SELECT rev FROM account WHERE id = ?1", [id], |row| {
        row.get(0)
    })?;
    let had = rev_column(had)?;
    let rev = Tid::next(Some(had), now_micros, CLOCK_ID).unwrap_or(had);
    let (root, _) = empty_tree();
    // Nobody ever reads it, and nobody has the key that it is signed with.
    let (commit, bytes) = signed(did, rev, root, &crate::keys::new_signing_key()?);
    tx.execute(
        "UPDATE account SET commit_cid = ?2, commit_bytes = ?3, rev = ?4, data_cid = ?5,
           handle = NULL, did_doc = NULL, signing_key = NULL, status = 'deleted'
         WHERE id = ?1",
        (
            id,
            commit.as_bytes().as_slice(),
            &bytes,
            crate::rev_value(rev),
            root.as_bytes().as_slice(),
        ),
    )?;
    let event = Event::Account {
        did,
        active: false,
        status: Some(DELETED),
    };
    append_event(tx, id, now_micros, &event)?;
    Ok(())
}
