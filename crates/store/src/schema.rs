//! The tables, and the settings every connection needs.

use crate::Error;
use rusqlite::Connection;

/// Marks the file as ours: "sPDS" in ASCII.
const APPLICATION_ID: i64 = 0x7350_4453;

/// The newest schema this code understands.
const VERSION: i64 = 1;

/// How much memory SQLite may use for its page cache, in KiB. Everything
/// beyond this lives on disk, which is what keeps a large import or export
/// from growing with the size of the repo.
pub(crate) const CACHE_KIB: i64 = 2048;

const V1: &str = "
CREATE TABLE account (
    id           INTEGER PRIMARY KEY,
    did          TEXT NOT NULL UNIQUE,
    commit_cid   BLOB NOT NULL,
    commit_bytes BLOB NOT NULL,
    rev          INTEGER NOT NULL,
    data_cid     BLOB NOT NULL
) STRICT;

-- Tree nodes. The key is the account and the CID together: two accounts can
-- hold the same node, and one deleting it must not take it from the other.
CREATE TABLE node (
    account INTEGER NOT NULL,
    cid     BLOB NOT NULL,
    bytes   BLOB NOT NULL,
    rev     INTEGER NOT NULL,
    PRIMARY KEY (account, cid)
) STRICT, WITHOUT ROWID;

-- Records, whole. Reading or listing them never touches the tree.
CREATE TABLE record (
    account    INTEGER NOT NULL,
    collection TEXT NOT NULL,
    rkey       TEXT NOT NULL,
    cid        BLOB NOT NULL,
    bytes      BLOB NOT NULL,
    rev        INTEGER NOT NULL,
    PRIMARY KEY (account, collection, rkey)
) STRICT, WITHOUT ROWID;
";

/// Applies the settings, checks the file is ours, and brings it up to the
/// current schema.
pub(crate) fn prepare(conn: &Connection) -> Result<(), Error> {
    // Write-ahead logging, and a sync on every commit: an acknowledged write
    // survives a power cut.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "cache_size", -CACHE_KIB)?;
    // Do not let the log file stay large after a big transaction.
    conn.pragma_update(None, "journal_size_limit", 4 * 1024 * 1024)?;

    let application: i64 = conn.query_row("PRAGMA application_id", [], |row| row.get(0))?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))?;
    match (application, version) {
        // A new, empty file.
        (0, 0) if tables == 0 => {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(V1)?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
            Ok(())
        }
        (APPLICATION_ID, VERSION) => Ok(()),
        (APPLICATION_ID, found) if found > VERSION => Err(Error::NewerSchema {
            found,
            supported: VERSION,
        }),
        (APPLICATION_ID, _) => Err(Error::Corrupt("unknown schema version")),
        _ => Err(Error::NotAStore),
    }
}
