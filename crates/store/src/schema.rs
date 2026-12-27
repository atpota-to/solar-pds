//! The tables, and the settings every connection needs.

use crate::Error;
use rusqlite::{Connection, Transaction, TransactionBehavior};

/// Marks the file as ours: "sPDS" in ASCII.
const APPLICATION_ID: i64 = 0x7350_4453;

/// The newest schema this code understands.
const VERSION: i64 = 16;

/// The modules this code knows, and the newest version of each one's tables
/// it understands. A module's tables have a version of their own, in the
/// `module` table, and are made by the first thing that needs them, so that a
/// store nobody uses the module in never has them.
const MODULES: [(&str, i64); 1] = [crate::space::MODULE];

/// How much memory SQLite may use for its page cache unless told otherwise,
/// in KiB. Everything beyond this lives on disk, which is what keeps a large
/// import or export from growing with the size of the repo.
pub(crate) const CACHE_KIB: u32 = 2048;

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

/// Work on the data that statements cannot do.
type DataStep = fn(&Connection) -> Result<(), Error>;

/// One step from a version of the schema to the next: statements, and then
/// a data step if there is one.
struct Migration {
    sql: &'static str,
    then: Option<DataStep>,
}

/// What takes a store from each version to the next: the first entry from 1
/// to 2, and so on. A new store is made at version 1 and brought up through
/// all of them, so there is one path to the newest schema, not two.
const MIGRATIONS: [Migration; 15] = [
    // An export of what is new since a revision reads these, so its cost
    // follows the size of the difference and not of the repo. Each also
    // holds the table's own key, which is the order a piece resumes in.
    Migration {
        sql: "
CREATE INDEX node_by_rev ON node (account, rev);
CREATE INDEX record_by_rev ON record (account, rev);
",
        then: None,
    },
    // Handles and DID documents, and blobs.
    Migration {
        sql: "
-- The handle, lowercase, and the DID document as canonical DRISL. Both are
-- given by the owner; until then neither is known.
ALTER TABLE account ADD COLUMN handle TEXT;
ALTER TABLE account ADD COLUMN did_doc BLOB;
CREATE UNIQUE INDEX account_by_handle ON account (handle) WHERE handle IS NOT NULL;

-- Blobs whose bytes are here, in files beside the store.
CREATE TABLE blob (
    account INTEGER NOT NULL,
    cid     BLOB NOT NULL,
    mime    TEXT NOT NULL,
    size    INTEGER NOT NULL,
    PRIMARY KEY (account, cid)
) STRICT, WITHOUT ROWID;

-- Which records refer to which blobs, and what each says about it. A blob
-- can be referred to and not be here, as after an import.
CREATE TABLE record_blob (
    account    INTEGER NOT NULL,
    cid        BLOB NOT NULL,
    collection TEXT NOT NULL,
    rkey       TEXT NOT NULL,
    mime       TEXT NOT NULL,
    size       INTEGER,
    PRIMARY KEY (account, cid, collection, rkey)
) STRICT, WITHOUT ROWID;
CREATE INDEX record_blob_by_record ON record_blob (account, collection, rkey);
",
        then: Some(crate::blob::find_references),
    },
    // Writes: the key that signs them, and the firehose's events.
    Migration {
        sql: "
-- One byte naming the curve, then the 32 secret bytes. Null when the box
-- does not hold the account's key, as for a repo imported and not moved.
ALTER TABLE account ADD COLUMN signing_key BLOB;

-- Each event as the frame the firehose sends. AUTOINCREMENT, so that a
-- number is never used twice, even after the oldest events are trimmed.
CREATE TABLE event (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    account INTEGER NOT NULL,
    time    INTEGER NOT NULL,
    frame   BLOB NOT NULL
) STRICT;
",
        then: None,
    },
    // Blobs taken in before a record refers to them, as for a new post.
    Migration {
        sql: "
-- When the blob was taken in, in microseconds since 1970. A blob no record
-- refers to is kept for a while after this and then removed. Null for
-- blobs taken in before this was kept, which a record referred to then.
ALTER TABLE blob ADD COLUMN added INTEGER;
",
        then: None,
    },
    // Signing in: app passwords, the sessions they open, and what the app
    // keeps for each account.
    Migration {
        sql: "
-- Secrets only this server knows, by name: the key its session tokens are
-- signed with.
CREATE TABLE secret (
    name  TEXT PRIMARY KEY,
    value BLOB NOT NULL
) STRICT;

-- App passwords. Each is 80 random bits, so it is kept as a SHA-256 of the
-- account's DID and the password: nothing slower is needed to keep it from
-- being guessed.
CREATE TABLE app_password (
    account    INTEGER NOT NULL,
    name       TEXT NOT NULL,
    hash       BLOB NOT NULL,
    privileged INTEGER NOT NULL,
    created    INTEGER NOT NULL,
    PRIMARY KEY (account, name)
) STRICT;

-- Refresh tokens given out and not yet used up, by their id. One that has
-- been used names the token that replaced it, so that the same one used
-- twice at once gets the same answer.
CREATE TABLE refresh_token (
    id           TEXT PRIMARY KEY,
    account      INTEGER NOT NULL,
    app_password TEXT NOT NULL,
    expires      INTEGER NOT NULL,
    next_id      TEXT
) STRICT;
CREATE INDEX refresh_token_by_account ON refresh_token (account, app_password);

-- Each account's preferences for the app, as canonical DRISL.
CREATE TABLE preference (
    account INTEGER PRIMARY KEY,
    bytes   BLOB NOT NULL
) STRICT;
",
        then: None,
    },
    // What tells an app password from a later one given the same name.
    Migration {
        sql: "
-- Sixteen random bytes in lowercase hex, which the access tokens of the
-- sessions an app password opens carry. Revoking one frees its name; a new
-- one of that name has a new key, and the old one's tokens stay refused.
-- Not secret: the tokens are the client's to read.
ALTER TABLE app_password ADD COLUMN token_key TEXT;
UPDATE app_password SET token_key = lower(hex(randomblob(16)));
",
        then: None,
    },
    // Accounts that are not active: one being moved in, or moved away.
    Migration {
        sql: "
-- Why the account is not active: 'deactivated'. Null for an active one.
ALTER TABLE account ADD COLUMN status TEXT;
",
        then: None,
    },
    // Each refresh token's session, so that signing out finds the whole
    // session at once, and a used token can be cleared after its grace.
    Migration {
        sql: "
-- The id of the session's first token. A later token's id begins with it.
ALTER TABLE refresh_token ADD COLUMN session TEXT;
WITH RECURSIVE chain(id, session) AS (
  SELECT id, id FROM refresh_token
    WHERE id NOT IN (SELECT next_id FROM refresh_token WHERE next_id IS NOT NULL)
  UNION SELECT t.next_id, chain.session FROM refresh_token t JOIN chain ON t.id = chain.id
    WHERE t.next_id IS NOT NULL
)
UPDATE refresh_token SET session = (SELECT session FROM chain WHERE chain.id = refresh_token.id);
UPDATE refresh_token SET session = id WHERE session IS NULL;
CREATE INDEX refresh_token_by_session ON refresh_token (session);
",
        then: None,
    },
    // The power state, as the box's supervisor sets it.
    Migration {
        sql: "
-- One row, or none for a store that has never been told, which is awake.
-- state is awake, thrifty, winding-down, asleep or waking; battery a
-- percentage; retry_after the seconds a client refused a write should wait;
-- since when the state was set, in microseconds; boot the kernel's name for
-- the boot of the machine it was set in, where it has one, or for awake and
-- thrifty the boot `wake` opened writes in.
CREATE TABLE power (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    state       TEXT NOT NULL,
    battery     INTEGER,
    retry_after INTEGER,
    since       INTEGER NOT NULL,
    boot        TEXT
) STRICT;
",
        then: None,
    },
    // OAuth: the password that approves an app, the apps approved, and the
    // challenges they were approved with.
    Migration {
        sql: "
-- The one password an account's owner approves an app with, on this server's
-- own page. It is 100 random bits, so a SHA-256 of the account's DID and the
-- password is kept, as for an app password. Not a row of app_password: it
-- opens no session by itself, and an app password must not open this page.
CREATE TABLE account_password (
    account INTEGER PRIMARY KEY,
    hash    BLOB NOT NULL,
    made    INTEGER NOT NULL
) STRICT;

-- One row for each app an account's owner has approved. It begins as the
-- code the app is sent back with and becomes the session once the app has
-- brought the code, so there is no table of codes. Tokens are not kept: each
-- is made from the id, sixteen random bytes, and the generation, with a key
-- in `secret`. What is long comes last, so that looking over the times does
-- not read it.
-- generation is 0 for a code, and then which refresh token is the current
-- one, so that an older one is known for what it is; brought, which one was
-- last used, so that an app whose answer was lost is told from someone with a
-- copy of its token; refreshes, whether the app may refresh at all; created, when it was approved, which a code's few
-- minutes run from; refreshed, when a code or a refresh token last moved it
-- on, by which the longest unused goes when there are too many, and that of
-- an app with a key ends when it is long unused; expires, when it is over
-- however it is used.
-- dpop_jkt is the thumbprint of the key its proofs are signed with, null
-- until the app has shown one, which may be when it brings the code. key_id,
-- key_x and key_y are the app's own key, null for an app without one, so
-- that what it signs is checked with nothing fetched; key_checked, when its
-- document was last seen to list that key, so that taking the key out of the
-- document ends the session.
-- client_id is the address of the app's document. redirect_uri and challenge
-- are what the app must bring with the code, and null once it has. asked is
-- the scopes as the app wrote them, and scope what they came to when the
-- owner approved, which is what the session may do until it ends.
CREATE TABLE oauth_session (
    id           BLOB PRIMARY KEY,
    account      INTEGER NOT NULL,
    generation   INTEGER NOT NULL,
    brought      INTEGER NOT NULL,
    refreshes    INTEGER NOT NULL,
    created      INTEGER NOT NULL,
    refreshed    INTEGER NOT NULL,
    expires      INTEGER NOT NULL,
    key_checked  INTEGER,
    dpop_jkt     TEXT,
    key_id       TEXT,
    key_x        TEXT,
    key_y        TEXT,
    client_id    TEXT NOT NULL,
    redirect_uri TEXT,
    challenge    TEXT,
    asked        TEXT NOT NULL,
    scope        TEXT NOT NULL
) STRICT;
-- For an account's list, for ending all of them, and for counting them.
CREATE INDEX oauth_session_account ON oauth_session (account);

-- The PKCE challenges apps were approved with in the last day, and when, so
-- that a request is approved once. Each is written with the DID of whoever
-- approved, a space between. Kept apart from the sessions, because one
-- stays used after its session has ended. session is the one it made, so
-- that pressing Allow twice gets the same code and not an error.
CREATE TABLE oauth_challenge (
    challenge TEXT PRIMARY KEY,
    session   BLOB NOT NULL,
    used      INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
",
        then: None,
    },
    // What any module of the store needs of it: a version of its own, a way
    // to keep a blob, and a place for an account's further keys.
    Migration {
        sql: "
-- The modules whose tables are here, and the version of each one's tables.
CREATE TABLE module (
    name    TEXT PRIMARY KEY,
    version INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- Blobs something other than a public record still needs, the module that
-- does, and what it says about each. Like record_blob, a row can be here
-- before the blob is. The public methods do not look here: a blob only this
-- names is not served to everybody.
CREATE TABLE blob_hold (
    account INTEGER NOT NULL,
    cid     BLOB NOT NULL,
    module  TEXT NOT NULL,
    mime    TEXT NOT NULL,
    size    INTEGER,
    PRIMARY KEY (account, cid, module)
) STRICT, WITHOUT ROWID;

-- A program of version 11 may still be running on this file: it looks at the
-- version only when it opens it, and lets a blob go by the public records
-- alone. With this its statement changes no row for a blob that is held, and
-- it removes a file only when a row went.
CREATE TRIGGER blob_is_held BEFORE DELETE ON blob
WHEN EXISTS (SELECT 1 FROM blob_hold h WHERE h.account = OLD.account AND h.cid = OLD.cid)
BEGIN
    SELECT RAISE(IGNORE);
END;

-- An account's keys besides the one its repo is signed with, by the name
-- each has in the account's DID document. 'atproto_kem' is a P-256 key, kept
-- as its 32 secret bytes.
CREATE TABLE account_key (
    account INTEGER NOT NULL,
    name    TEXT NOT NULL,
    key     BLOB NOT NULL,
    PRIMARY KEY (account, name)
) STRICT, WITHOUT ROWID;
",
        then: None,
    },
    // Event numbers with gaps: what could be told from the numbers alone
    // while they had none.
    Migration {
        sql: "
-- The numbers about the log are kept right by the table itself, whoever
-- writes: a program of version 12 may still be running on this file.
CREATE TRIGGER event_comes AFTER INSERT ON event
BEGIN
    UPDATE sqlite_sequence SET seq = seq + 1 WHERE name = 'event_kept';
END;
CREATE TRIGGER event_goes AFTER DELETE ON event
BEGIN
    UPDATE sqlite_sequence SET seq = seq - 1 WHERE name = 'event_kept';
    UPDATE sqlite_sequence SET seq = max(seq, OLD.seq) WHERE name = 'event_trimmed';
END;
",
        then: Some(note_events),
    },
    // How many bytes the log has, so that it can be bounded by them.
    Migration {
        sql: "
CREATE TRIGGER event_bytes_come AFTER INSERT ON event
BEGIN
    UPDATE sqlite_sequence SET seq = seq + length(NEW.frame) WHERE name = 'event_bytes';
END;
CREATE TRIGGER event_bytes_go AFTER DELETE ON event
BEGIN
    UPDATE sqlite_sequence SET seq = seq - length(OLD.frame) WHERE name = 'event_bytes';
END;
-- A program of version 12 puts an event in empty and fills it after.
CREATE TRIGGER event_bytes_change AFTER UPDATE OF frame ON event
BEGIN
    UPDATE sqlite_sequence SET seq = seq + length(NEW.frame) - length(OLD.frame)
    WHERE name = 'event_bytes';
END;
",
        then: Some(note_events),
    },
    // What is read of the battery and the panel, and whose box it is.
    //
    // The newest reading goes beside the state. `read` is when it was kept, in
    // microseconds since the Unix epoch, null until there is one, and `read_boot` the
    // kernel's name for the boot of the machine then. `sun` and `draw` are what comes in
    // and what goes out, in thousandths of a watt, `capacity` what the battery holds, in
    // thousandths of a watt-hour, and `zone` how far the clock on the wall is ahead of
    // UTC, in seconds. Null is what is not known.
    //
    // `power_sum` has what the readings of an hour, where `day` is 0, or of a day, where
    // it is 1, come to. `at` is when it began, in seconds since 1970 by the clock on the
    // wall, `battery` the last percentage in it, `low` and `high` the least and the most.
    // `sun` and `draw` are energy, in thousandths of a watt second, and the two with
    // `secs` over how many seconds each was measured, where none is nothing known.
    //
    // `box_owner` has the number of the account that is named as the owner of the box, in
    // one row, or none.
    Migration {
        sql: "
ALTER TABLE power ADD COLUMN read INTEGER;
ALTER TABLE power ADD COLUMN read_boot TEXT;
ALTER TABLE power ADD COLUMN sun INTEGER;
ALTER TABLE power ADD COLUMN draw INTEGER;
ALTER TABLE power ADD COLUMN capacity INTEGER;
ALTER TABLE power ADD COLUMN zone INTEGER;
CREATE TABLE power_sum (
    day       INTEGER NOT NULL,
    at        INTEGER NOT NULL,
    battery   INTEGER,
    low       INTEGER,
    high      INTEGER,
    sun       INTEGER NOT NULL,
    sun_secs  INTEGER NOT NULL,
    draw      INTEGER NOT NULL,
    draw_secs INTEGER NOT NULL,
    PRIMARY KEY (day, at)
) STRICT, WITHOUT ROWID;
CREATE TABLE box_owner (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    account INTEGER NOT NULL
) STRICT;
",
        then: None,
    },
    // Nothing in the tables. What is kept of an identity on its way is in rows of `secret`
    // that a program of version 15 does not look at: it would take a post for an account
    // that is being copied away. So it is not to open a store that may have them.
    Migration {
        sql: "",
        then: None,
    },
];

/// Makes whichever is missing of the four numbers about the event log, from
/// the events there are.
///
/// They are rows of the table where SQLite keeps the last number it gave out
/// for each table: `event` is that, `event_trimmed` is the number of the newest
/// event trimmed away, 0 if none was, `event_kept` how many events there are, and
/// `event_bytes` how many bytes their frames have. The last three are in there
/// because every new event writes that page as it is. A table of their own would
/// be one page more in every commit.
///
/// Version 13 brought them, and version 14 the bytes. They can be missing later as well: `.recover`
/// leaves them out if that page was damaged. Nothing else would make them again,
/// and without them no reader is told that it missed something, the log has no
/// bound, and a number could be given that is lower than those there are. Where
/// nothing was trimmed, a reader may be told for nothing that it missed
/// something, since that cannot be told from the events.
fn note_events(conn: &Connection) -> Result<(), Error> {
    Ok(conn.execute_batch(
        "
INSERT INTO sqlite_sequence (name, seq)
SELECT 'event', (SELECT coalesce(max(seq), 0) FROM event)
WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'event');
INSERT INTO sqlite_sequence (name, seq)
SELECT 'event_trimmed', coalesce(
    (SELECT min(seq) - 1 FROM event),
    (SELECT seq FROM sqlite_sequence WHERE name = 'event'))
WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'event_trimmed');
INSERT INTO sqlite_sequence (name, seq)
SELECT 'event_kept', (SELECT count(*) FROM event)
WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'event_kept');
INSERT INTO sqlite_sequence (name, seq)
SELECT 'event_bytes', (SELECT coalesce(sum(length(frame)), 0) FROM event)
WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'event_bytes');
",
    )?)
}

/// What the file says about itself.
struct Identity {
    /// Whose file it is.
    application: i64,
    /// The version of its schema.
    version: i64,
    /// How many tables, indexes and triggers it has.
    entries: i64,
    /// The modules whose tables are in it, a line for each: its name, a space
    /// and the version. Asked only of a file at this code's own version, since
    /// others may not have the table.
    modules: Option<String>,
    /// How many of the tables and indexes are those for spaces.
    of_spaces: i64,
    /// How many of the four numbers about the event log are there: see
    /// [`note_events`].
    notes: i64,
}

/// Three separate questions, so they have to be asked inside one transaction
/// to get one consistent answer. The modules and the numbers about the event log
/// come with the third: a question of their own at every opening would cost
/// memory for as long as the store is open. The numbers are looked for one by
/// one, since for a `DISTINCT` or an `IN` SQLite makes a table in memory, with
/// a cache of its own of 170 KB.
fn read_identity(conn: &Connection) -> Result<Identity, Error> {
    let application: i64 = conn.query_row("PRAGMA application_id", [], |row| row.get(0))?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let third = if (application, version) == (APPLICATION_ID, VERSION) {
        "SELECT count(*), (SELECT group_concat(name || ' ' || version, char(10)) FROM module),
           count(CASE WHEN name GLOB 'space*' AND sql IS NOT NULL THEN 1 END),
           (SELECT coalesce(max(name = 'event') + max(name = 'event_trimmed')
              + max(name = 'event_kept') + max(name = 'event_bytes'), 0) FROM sqlite_sequence)
         FROM sqlite_schema"
    } else {
        "SELECT count(*), NULL, 0, 0 FROM sqlite_schema"
    };
    let (entries, modules, of_spaces, notes) = conn.query_row(third, [], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })?;
    Ok(Identity {
        application,
        version,
        entries,
        modules,
        of_spaces,
        notes,
    })
}

/// The same, as of one moment. Without the transaction, another process
/// creating the store between two of the questions gives an answer that
/// matches no state the file was ever in.
fn identity(conn: &Connection) -> Result<Identity, Error> {
    let tx = conn.unchecked_transaction()?;
    let found = read_identity(&tx)?;
    tx.commit()?;
    Ok(found)
}

/// Refuses a file with the tables of a module this code does not know, or of
/// a version of one that it does not: what they need of the rest of the store
/// is not known either. Returns whether there are tables for spaces.
fn known_modules(modules: Option<&str>) -> Result<bool, Error> {
    let mut spaces = false;
    for line in modules.unwrap_or_default().lines() {
        let (name, version) = line
            .rsplit_once(' ')
            .and_then(|(name, version)| Some((name, version.parse::<i64>().ok()?)))
            .ok_or(Error::Corrupt("a module's version cannot be read"))?;
        let supported = MODULES
            .iter()
            .find(|(known, _)| *known == name)
            .map_or(0, |(_, newest)| *newest);
        if version > supported || supported == 0 {
            return Err(Error::NewerSchema {
                module: Some(name.to_owned()),
                found: version,
                supported,
            });
        }
        spaces |= name == crate::space::MODULE.0;
    }
    Ok(spaces)
}

/// Checks the file is ours, creates the tables if it is new and `create`
/// allows, and applies the settings.
///
/// Nothing about the file is changed until it is known to be a store or
/// known to be empty: somebody else's database is left exactly as it was.
///
/// Returns whether the store has tables for spaces.
pub(crate) fn prepare(conn: &Connection, create: bool) -> Result<bool, Error> {
    let mut file = identity(conn)?;
    match (file.application, file.version, file.entries) {
        (APPLICATION_ID, VERSION.., _) => {}
        (APPLICATION_ID, 1.., _) => {
            upgrade(conn)?;
            file = identity(conn)?;
        }
        (APPLICATION_ID, _, _) => return Err(Error::Corrupt("unknown schema version")),
        (0, 0, 0) if create => {
            // A new, empty file. Take the write lock before looking again:
            // another process may be creating the same store at this moment.
            let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
            let again = read_identity(&tx)?;
            if (again.application, again.version, again.entries) == (0, 0, 0) {
                tx.execute_batch(V1)?;
                tx.pragma_update(None, "application_id", APPLICATION_ID)?;
                tx.pragma_update(None, "user_version", 1)?;
            }
            tx.commit()?;
            let made = identity(conn)?;
            if made.application != APPLICATION_ID || !(1..=VERSION).contains(&made.version) {
                return Err(Error::NotAStore);
            }
            upgrade(conn)?;
            file = identity(conn)?;
        }
        (0, 0, 0) => return Err(Error::NoSuchStore),
        _ => return Err(Error::NotAStore),
    }
    // Asked of what is there now: a newer program may have been the one to
    // bring the file up to date.
    if file.version > VERSION {
        return Err(Error::NewerSchema {
            module: None,
            found: file.version,
            supported: VERSION,
        });
    }
    let spaces = known_modules(file.modules.as_deref())?;

    // Write-ahead logging, and a sync on every commit: an acknowledged write
    // survives a power cut.
    write_ahead_logging(conn)?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "cache_size", -i64::from(CACHE_KIB))?;
    // Do not let the log file stay large after a big transaction.
    conn.pragma_update(None, "journal_size_limit", 4 * 1024 * 1024)?;
    // What is deleted is written over with zeros in the pages that are written anyway.
    // Not in the ones that are let go as a whole: `ON` would write those too, which
    // costs a tenth more for each post once old events are cleared with it.
    conn.pragma_update(None, "secure_delete", "FAST")?;
    // Scratch space for sorting goes to disk next to the store, not to a
    // temporary directory that on a small board is often memory.
    conn.pragma_update(None, "temp_store", "FILE")?;
    // A statement is worked out once and kept. Without this SQLite works some
    // out again each time they are given a new value, in case another way of
    // looking suits it better, which with these tables none ever does.
    conn.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG,
        true,
    )?;
    if file.notes < 4 {
        patiently(conn, |conn| {
            // Another process may be at it as well: each looks for itself what
            // is missing, once it has the write lock.
            let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
            note_events(&tx)?;
            Ok(tx.commit()?)
        })?;
    }
    if spaces {
        patiently(conn, |conn| crate::space::complete(conn, file.of_spaces))?;
    }
    Ok(spaces)
}

/// Brings a store made by an older version up to this one, a step at a
/// time, each step in a transaction of its own.
///
/// Another process may be upgrading the same file at this moment, so each
/// step takes the write lock and then looks at the version again: whoever is
/// second finds the work done.
fn upgrade(conn: &Connection) -> Result<(), Error> {
    patiently(conn, upgrade_steps)
}

/// The store cannot be read until it is brought up to date, and that needs the
/// write lock. Another process may hold it for a while, as an import does, so
/// this waits longer for it than for an ordinary write.
fn patiently(
    conn: &Connection,
    step: impl FnOnce(&Connection) -> Result<(), Error>,
) -> Result<(), Error> {
    conn.busy_timeout(UPGRADE_WAIT)?;
    let result = step(conn);
    conn.busy_timeout(WAIT)?;
    result
}

/// How long to wait for another process's lock: SQLite's busy timeout.
pub(crate) const WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long to wait for the write lock to upgrade a store.
const UPGRADE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

fn upgrade_steps(conn: &Connection) -> Result<(), Error> {
    loop {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let found = read_identity(&tx)?.version;
        if found >= VERSION {
            tx.commit()?;
            return Ok(());
        }
        let step = usize::try_from(found - 1)
            .ok()
            .and_then(|i| MIGRATIONS.get(i))
            .ok_or(Error::Corrupt("unknown schema version"))?;
        tx.execute_batch(step.sql)?;
        if let Some(then) = step.then {
            then(&tx)?;
        }
        tx.pragma_update(None, "user_version", found + 1)?;
        tx.commit()?;
    }
}

/// Puts the file in write-ahead mode if it is not already.
///
/// The mode is kept in the file, so this only does anything the first time.
/// Switching needs the file to itself for a moment, and unlike every other
/// lock SQLite does not wait for that one: with another process opening the
/// same new store it simply fails. So the waiting is done here.
fn write_ahead_logging(conn: &Connection) -> Result<(), Error> {
    let mut last = None;
    for attempt in 0..200u64 {
        let switched = conn
            .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0));
        match switched {
            // A database in memory has no log and says so. Only tests use one.
            Ok(mode) if mode.eq_ignore_ascii_case("wal") || mode.eq_ignore_ascii_case("memory") => {
                return Ok(());
            }
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(failure, message))
                if matches!(
                    failure.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) =>
            {
                last = Some(rusqlite::Error::SqliteFailure(failure, message));
            }
            Err(e) => return Err(e.into()),
        }
        std::thread::sleep(std::time::Duration::from_millis(2 + attempt.min(20)));
    }
    Err(last.map_or(
        Error::Corrupt("the store could not be put in write-ahead mode"),
        Error::from,
    ))
}
