//! The tables spaces are kept in, and when they are made.

use crate::Error;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

/// The module's name in the `module` table, and the version of its tables.
pub(crate) const MODULE: (&str, i64) = ("space", 1);

/// Version 1 of the tables. Revisions are the integers `rev_value` makes, CIDs
/// their 36 bytes, times microseconds since 1970.
///
/// Each statement makes what it names only if it is not there, and each name
/// begins with `space`: see [`complete`]. A table or an index can be added here
/// without another version, as long as a program that does not know it does no
/// harm by that. A column cannot.
const V1: &str = "
-- Every space an account here has a repo in or is the authority of. A row is
-- never deleted, so that neither of the revisions that hang on it goes back
-- when a space is deleted and made again.
-- host is the account that is the space's authority, null while that is not an
-- account here. policy is its JSON, null when the space is not hosted here or
-- has been deleted. rev is the space's own revision, which counts what happens
-- to its writers. deleted is when it was deleted, and was_personal whether
-- only the authority may be told so. In a space that has a policy, deleted is
-- when a move brought that here, until the space is let go of or the account
-- is deactivated, and null if no move did.
CREATE TABLE IF NOT EXISTS space (
    id           INTEGER PRIMARY KEY,
    uri          TEXT NOT NULL UNIQUE,
    host         INTEGER,
    policy       TEXT,
    rev          INTEGER,
    deleted      INTEGER,
    was_personal INTEGER NOT NULL DEFAULT 0
) STRICT;

-- An account's repo in a space: its head. A row is never deleted, for the
-- same reason.
-- rows is the number its rows in the four tables below go by. It is not the
-- id, so that all of them can be replaced at once by pointing here at others.
-- ops is how many operations its log has, and floor the highest revision let
-- go from it.
-- told is the revision the space's host has taken word of: null for none, and
-- lower than rev when word is owed. owed_since is when trying to tell it first
-- failed, or 0 once it has been given up on, and tries how often it has
-- failed. They are in the commit's own row, so what is owed is on disk with
-- what it is owed for.
-- source_rev and source_data are the head of the archive the repo came from,
-- which is before rev, or once the account has moved away and the repo has gone
-- along, the head it had then, which is rev and data themselves. Null for a
-- repo that was made here, and from when it is first written to here or the
-- account is deactivated.
CREATE TABLE IF NOT EXISTS space_repo (
    id          INTEGER PRIMARY KEY,
    space       INTEGER NOT NULL,
    account     INTEGER NOT NULL,
    rows        INTEGER NOT NULL,
    rev         INTEGER NOT NULL,
    data        BLOB NOT NULL,
    ops         INTEGER NOT NULL,
    floor       INTEGER,
    told        INTEGER,
    owed_since  INTEGER,
    tries       INTEGER NOT NULL DEFAULT 0,
    source_rev  INTEGER,
    source_data BLOB,
    UNIQUE (account, space)
) STRICT;
-- Those whose hosts have word to come, so that seeing that there are none does
-- not take reading every repo. A query finds it only if it says the same, in
-- the same words: see notices.
CREATE INDEX IF NOT EXISTS space_repo_owed ON space_repo (id)
    WHERE (told IS NULL OR told < rev) AND (tries < 8 OR owed_since IS NOT 0);

-- Numbers for rows that are no repo's. since is null when the rows are left
-- over and are to be cleared away, and otherwise when whatever is filling them
-- was last seen at work. AUTOINCREMENT, so that a number is never used twice:
-- one that was cleared under an import cannot have become another's.
CREATE TABLE IF NOT EXISTS space_spare (
    rows    INTEGER PRIMARY KEY AUTOINCREMENT,
    account INTEGER NOT NULL,
    since   INTEGER
) STRICT;

-- A repo's set hash, 2,048 bytes, apart from its head so that heads are read
-- without it. No row when the repo is empty.
CREATE TABLE IF NOT EXISTS space_state (
    repo  INTEGER PRIMARY KEY,
    state BLOB NOT NULL
) STRICT;

-- Records, whole. path is the collection, a slash and the record key in one
-- column, since its order as a whole is the order an archive is written in. A
-- table with a rowid, because records of one or two kilobytes would each take
-- a page of their own without one.
CREATE TABLE IF NOT EXISTS space_record (
    id    INTEGER PRIMARY KEY,
    repo  INTEGER NOT NULL,
    path  TEXT NOT NULL,
    cid   BLOB NOT NULL,
    bytes BLOB NOT NULL,
    UNIQUE (repo, path)
) STRICT;

-- The log of operations. cid is null for a delete and prev for a create.
CREATE TABLE IF NOT EXISTS space_op (
    repo INTEGER NOT NULL,
    rev  INTEGER NOT NULL,
    idx  INTEGER NOT NULL,
    path TEXT NOT NULL,
    cid  BLOB,
    prev BLOB,
    PRIMARY KEY (repo, rev, idx)
) STRICT, WITHOUT ROWID;

-- Which records name which blobs, and what each says about it. blob_hold has
-- a row for a blob while any row here, of any of the account's repos, has it.
CREATE TABLE IF NOT EXISTS space_record_blob (
    repo INTEGER NOT NULL,
    cid  BLOB NOT NULL,
    path TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER,
    PRIMARY KEY (repo, cid, path)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS space_record_blob_by_record ON space_record_blob (repo, path);

-- The rest is for a space whose authority is here.

-- Its members, and what each may do.
CREATE TABLE IF NOT EXISTS space_member (
    space INTEGER NOT NULL,
    did   TEXT NOT NULL,
    read  INTEGER NOT NULL,
    write INTEGER NOT NULL,
    PRIMARY KEY (space, did)
) STRICT, WITHOUT ROWID;

-- Its writers: whose repos hold something in it, and where each stands as its
-- host last said. space_rev is the space's revision when it did. A writer that
-- was taken out stays for a while, with when, so that those who catch up learn
-- of it.
CREATE TABLE IF NOT EXISTS space_writer (
    space     INTEGER NOT NULL,
    did       TEXT NOT NULL,
    repo_rev  INTEGER NOT NULL,
    data      BLOB NOT NULL,
    space_rev INTEGER NOT NULL,
    removed   INTEGER,
    PRIMARY KEY (space, did)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS space_writer_by_rev ON space_writer (space, space_rev);

-- Services that asked to be told of what happens in it. who is the DID or the
-- network that registered one, and expires when the credential it was last
-- given ends.
-- owed is 0 for nothing, 1 for word that the registration has ended, 2 for
-- word that the space was deleted, and 3 once the first has been given.
-- owed_since is when that began, for 3 when it was told, and tries how often
-- telling it has failed.
CREATE TABLE IF NOT EXISTS space_listener (
    id         INTEGER PRIMARY KEY,
    space      INTEGER NOT NULL,
    endpoint   TEXT NOT NULL,
    token      TEXT NOT NULL,
    who        TEXT NOT NULL,
    expires    INTEGER NOT NULL,
    owed       INTEGER NOT NULL DEFAULT 0,
    owed_since INTEGER,
    tries      INTEGER NOT NULL DEFAULT 0,
    UNIQUE (space, endpoint, token)
) STRICT;
-- Those that are owed word, for the same reason: see listeners.
CREATE INDEX IF NOT EXISTS space_listener_owed ON space_listener (id) WHERE owed IN (1, 2);

-- For a space that a move brought. Its set of writers is a copy then, and since
-- is the revision from which on word of a repo may not be in that: the server it
-- came from may have taken it after it was asked for the copy. Whatever is of
-- before that and not in the set was known there. coming is 1 until the
-- authority is active here, and 0 afterwards.
CREATE TABLE IF NOT EXISTS space_since (
    space  INTEGER PRIMARY KEY,
    since  INTEGER NOT NULL,
    coming INTEGER NOT NULL
) STRICT;

-- Credentials an authority elsewhere has taken back: the space's reference,
-- the first sixteen bytes of the SHA-256 of the credential's id, and until
-- when it has to be remembered.
CREATE TABLE IF NOT EXISTS space_revoked (
    space TEXT NOT NULL,
    jti   BLOB NOT NULL,
    until INTEGER NOT NULL,
    PRIMARY KEY (space, jti)
) STRICT, WITHOUT ROWID;
";

/// Whether the tables are there. Every read asks, and finds nothing if not:
/// without them its statements would be errors.
pub(super) fn present(conn: &Connection) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM module WHERE name = ?1")?
        .query_row([MODULE.0], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Makes the tables if they are not there, inside the transaction of the
/// first thing that writes: the tables, their version and what is written are
/// there together or not at all.
pub(super) fn ensure(tx: &Transaction<'_>) -> Result<(), Error> {
    if present(tx)? {
        return Ok(());
    }
    tx.execute_batch(V1)?;
    tx.execute("INSERT INTO module (name, version) VALUES (?1, ?2)", MODULE)?;
    Ok(())
}

/// Makes what of the tables a store lacks that has been made by an older program
/// with the same version of them. `there` is how many tables and indexes it has
/// for spaces.
///
/// The version stays as it is, so that the older program can still open it.
pub(crate) fn complete(conn: &Connection, there: i64) -> Result<(), Error> {
    if usize::try_from(there).is_ok_and(|there| there >= V1.matches(" IF NOT EXISTS ").count()) {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    tx.execute_batch(V1)?;
    tx.commit()?;
    Ok(())
}

/// How SQLite goes about a query, step by step, in a store with these tables.
#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(super) fn plan(sql: &str) -> Vec<String> {
    let conn = Connection::open_in_memory().unwrap();
    crate::schema::prepare(&conn, true).unwrap();
    let tx = conn.unchecked_transaction().unwrap();
    ensure(&tx).unwrap();
    let mut asked = tx.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let steps = asked.raw_query().mapped(|row| row.get(3));
    steps.collect::<Result<_, _>>().unwrap()
}
