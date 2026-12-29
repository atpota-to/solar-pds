//! What can go wrong.

use solarpds_drisl::Cid;
use solarpds_repo::{CarError, CommitError};
use std::fmt;

/// A failure of the store itself.
#[derive(Debug)]
pub enum Error {
    /// SQLite reported an error.
    Sqlite(Box<rusqlite::Error>),
    /// Reading or writing a file failed.
    Io(std::io::Error),
    /// The file is a SQLite database, but not one this code made.
    NotAStore,
    /// There is no store at that path, and the caller did not ask for one to
    /// be created.
    NoSuchStore,
    /// The store, or a file beside it, cannot be opened or made.
    NotOpened {
        /// Which file it is.
        path: std::path::PathBuf,
        /// What the system says, which SQLite does not pass on.
        why: std::io::Error,
    },
    /// The path cannot be used: it is not valid UTF-8, or cannot be made
    /// absolute.
    Path,
    /// The file was written by a newer version of this code.
    NewerSchema {
        /// The module whose tables they are, or none if it is the store's own
        /// schema that is newer.
        module: Option<String>,
        /// The version the file says it is.
        found: i64,
        /// The newest version this code understands: 0 for a module it does
        /// not know.
        supported: i64,
    },
    /// Something in the file breaks a rule the store relies on.
    Corrupt(&'static str),
    /// No account with that DID.
    NoSuchAccount,
    /// The repo was written to while something was reading it in pieces.
    Changed,
    /// Another account already has this handle.
    HandleTaken(String),
    /// An account for this DID has been begun here, with keys of its own, and is not
    /// finished. See [`Store::begin_account`](crate::Store::begin_account).
    Begun(String),
    /// The store, or its `-wal` or `-shm` file, can be read or changed by
    /// users other than its owner, so it may not hold a signing key.
    NotPrivate(std::path::PathBuf),
    /// The folder that the store is in is somebody else's, or others can write in it.
    /// They could put another store in its place, so it may not hold a signing key.
    OpenFolder(std::path::PathBuf),
    /// A name that is empty, longer than 64 characters, or holds a control
    /// character.
    BadName,
    /// A line for the front page that is empty, too long, or has a character in it that
    /// cannot be seen.
    BadLine,
    /// What was to be kept is longer than the store keeps.
    TooLong,
    /// The bytes given are not a key of the kind that was to be kept.
    BadKey,
    /// The account already has something by this name.
    NameTaken(String),
    /// The account has as many app passwords as one may have.
    TooMany,
    /// The write-ahead log could not be emptied: a reader or a writer held
    /// part of it.
    Busy,
    /// Writes are closed: the server is winding down or waking (see
    /// [`PowerState`](crate::PowerState)).
    WritesClosed,
    /// No writes to this account are taken for a while: it is on its way to another server,
    /// or its identity is with another one. Another account's go on. Whoever is asked over
    /// the network answers that it is to be tried again later.
    NoWrites(crate::NoWrites),
    /// What was read of the DID is older than what this store has seen of it. It is worth
    /// nothing, and the DID is to be read again.
    Behind,
    /// Something of the account changed here since [`Store::before`](crate::Store::before).
    /// Nothing was done, and all is to be read again.
    Moved,
    /// An operation of the DID is on its way, made by this command.
    OnItsWay(crate::Maker),
    /// The operation does not follow the chain that was read.
    BadOperation,
    /// The signing key that the DID or the operation names is not one that this store has
    /// for the account.
    OtherKey,
    /// The DID names the account's signing key here, so the account has not left.
    StillNamed,
    /// The account is active here, and only one that is not can be deleted.
    StillActive,
    /// A door is open for the account, or for some account.
    DoorOpen,
    /// No door is open for the account, or not that one.
    NoDoor,
    /// The code is not the one that was made last, or was used for another operation.
    WrongCode,
    /// More would come in through the door than it takes.
    DoorFull,
    /// The operation does not name the newest of the store's own keys: another was made
    /// since. See [`Store::new_plc_rotation_key`](crate::Store::new_plc_rotation_key).
    OldStoreKey,
    /// No copy of the store can be made in that folder, and why.
    BadFolder(String),
    /// The making of a copy was ended before it was done.
    CopyStopped,
}

impl Error {
    /// Whether it is only that another connection, of this program or of
    /// another, had the store for longer than is waited for: the same again
    /// a little later may well do.
    pub fn is_busy(&self) -> bool {
        match self {
            Error::Busy => true,
            Error::Sqlite(e) => matches!(
                e.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            ),
            _ => false,
        }
    }

    /// Whether it is that there is no room for more, on the disk or for whoever
    /// runs this.
    pub fn is_full(&self) -> bool {
        use std::io::ErrorKind::{FileTooLarge, QuotaExceeded, StorageFull};
        match self {
            Error::Io(e) | Error::NotOpened { why: e, .. } => {
                matches!(e.kind(), StorageFull | QuotaExceeded | FileTooLarge)
            }
            // The second is all that SQLite says where the `-shm` file cannot be made as
            // long as it has to be.
            Error::Sqlite(e) => {
                e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull)
                    || e.sqlite_error().map(|e| e.extended_code)
                        == Some(rusqlite::ffi::SQLITE_IOERR_SHMSIZE)
            }
            _ => false,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // By this name whichever of the two it is, since the one says "disk I/O error".
            Error::Sqlite(_) if self.is_full() => f.write_str("database: database or disk is full"),
            Error::Sqlite(e) => write!(f, "database: {e}"),
            Error::Io(e) => write!(f, "file: {e}"),
            Error::NotAStore => f.write_str("the file is a database, but not one of ours"),
            Error::NoSuchStore => f.write_str("there is no store at that path"),
            Error::NotOpened { path, why } => {
                write!(f, "{} cannot be opened: {why}", path.display())?;
                if why.kind() == std::io::ErrorKind::PermissionDenied {
                    f.write_str(
                        ". A store is its owner's alone: run this as the user whose it is, and \
                         see that its folder and every file beside it are that user's",
                    )?;
                }
                Ok(())
            }
            Error::Path => f.write_str("the store's path must be valid UTF-8"),
            Error::NewerSchema {
                module: None,
                found,
                supported,
            } => write!(
                f,
                "the store was written by a newer version (schema {found}; this one knows up to {supported})"
            ),
            Error::NewerSchema {
                module: Some(module),
                supported: 0,
                ..
            } => write!(
                f,
                "the store was written by a newer version: it has tables for {module:?}, which this one does not know"
            ),
            Error::NewerSchema {
                module: Some(module),
                found,
                supported,
            } => write!(
                f,
                "the store was written by a newer version: its tables for {module:?} are version {found}, and this one knows up to {supported}"
            ),
            Error::Corrupt(what) => write!(f, "the store is damaged: {what}"),
            Error::NoSuchAccount => f.write_str("no account with that DID"),
            Error::Changed => f.write_str("the repo changed while it was being read"),
            Error::HandleTaken(handle) => {
                write!(f, "another account already has the handle {handle}")
            }
            Error::Begun(did) => write!(
                f,
                "{did} was begun here with `create-account --handle` and is not finished. Its \
                 keys are kept with that, so its account is made in no other way. The same \
                 `solarpds create-account <store> --handle <handle> --hostname <name>` as then \
                 goes on with it, and `solarpds create-account <store> --forget {did}` gives it up"
            ),
            Error::NotPrivate(path) => write!(
                f,
                "{} can be read by other users, and a signing key must not be; \
                 make the store and its -wal and -shm files its owner's alone (chmod 600)",
                path.display()
            ),
            Error::OpenFolder(path) => write!(
                f,
                "others can write in the folder {}, and could put another store in the place of \
                 this one; make it whoever's the store is, and theirs alone (chown and chmod 700)",
                path.display()
            ),
            Error::BadName => {
                f.write_str("a name must be 1 to 64 characters, none of them control characters")
            }
            Error::BadLine => f.write_str(
                "a line for the front page has 1 to 300 characters, and none that cannot be seen: \
                 no line break, and not what joins some emoji into one. `solarpds front-page \
                 <store> --default` brings back the usual one",
            ),
            Error::TooLong => f.write_str("that is too long to keep"),
            Error::BadKey => f.write_str("the bytes given are not a P-256 key"),
            Error::NameTaken(name) => write!(f, "the account already has one named {name:?}"),
            Error::TooMany => write!(
                f,
                "this account has {} app passwords, and that is the most: revoke one first",
                crate::session::MAX_APP_PASSWORDS
            ),
            Error::Busy => f.write_str(
                "the write-ahead log is in use by a reader or writer, and could not be emptied",
            ),
            Error::WritesClosed => {
                f.write_str("writes are closed: `solarpds wake <store>` opens them")
            }
            Error::NoWrites(no) => write!(f, "{no}"),
            Error::Behind => f.write_str(
                "what was read of the DID is older than what this store has seen of it: the PLC \
                 directory is a little late, so try again in a minute",
            ),
            Error::Moved => f.write_str(
                "something of the account changed here while its DID was looked up: try again",
            ),
            Error::OnItsWay(maker) => write!(
                f,
                "an operation of `solarpds {}` is on its way for this DID, and what became of it \
                 is not known yet. The same command goes on with it, and `solarpds {}` with \
                 `--close` takes it back",
                maker.name(),
                maker.closed_by()
            ),
            Error::BadOperation => {
                f.write_str("the operation does not follow the DID's chain as it was read")
            }
            Error::OtherKey => f.write_str(
                "that names another signing key than the one this store has for the account",
            ),
            Error::StillNamed => f.write_str("the DID still names the account's key at this server"),
            Error::StillActive => {
                f.write_str("the account is active here: `solarpds deactivate` comes first")
            }
            Error::DoorOpen => {
                f.write_str(
                    "a door is open: `solarpds let-in <store> <did> --close` closes it, and \
                     `let-out` one that leads out",
                )
            }
            Error::NoDoor => f.write_str("no such door is open for this account"),
            Error::WrongCode => f.write_str(
                "that is not the code that `solarpds let-out --code` made last, or it has been used",
            ),
            Error::DoorFull => f.write_str(
                "that is more than the door takes in: `solarpds let-in` with `--most <GB>` has it \
                 take more",
            ),
            Error::OldStoreKey => f.write_str(
                "the operation does not name the newest key that this store signs such operations \
                 with",
            ),
            Error::BadFolder(why) => f.write_str(why),
            Error::CopyStopped => {
                f.write_str("the copy was ended before it was done, and the one from before stays")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(Box::new(e))
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Why an import was refused. Nothing is kept from a refused import.
#[derive(Debug)]
pub enum ImportError {
    /// The store failed.
    Store(Error),
    /// The input is not a valid CAR file.
    Car(CarError),
    /// The CAR header lists no root, so there is no commit to start from.
    NoRoot,
    /// A block's bytes do not hash to the CID that names it.
    HashMismatch(Cid),
    /// The commit the header names is not in the file.
    MissingCommit(Cid),
    /// The commit is not a valid commit.
    Commit(CommitError),
    /// The commit is for a different account than the caller expected.
    WrongDid {
        /// The DID in the commit.
        found: String,
    },
    /// The commit's signature does not verify against the key given.
    BadSignature,
    /// The commit's revision is later than any revision could follow, or
    /// further in the future than the caller allows.
    RevOutOfRange,
    /// The store already has a repo for this account.
    AccountExists(String),
    /// The repo names the same records at so many paths that storing it
    /// would take more than twice the size of what was sent. Records are
    /// stored once per path, so a small file that repeats one large record
    /// could otherwise fill the disk.
    TooMuchRepetition,
    /// The tree is missing a node or breaks a structural rule.
    Tree(String),
    /// A key in the tree is not `<collection>/<record key>`.
    InvalidPath(String),
    /// The tree names a record that is not in the file.
    MissingRecord {
        /// The record's path.
        path: String,
        /// The CID the tree gives for it.
        cid: Cid,
    },
    /// A record is not canonical DRISL, contains a float, is not a map, or
    /// has a `$type` that is not non-empty text.
    Record {
        /// The record's path.
        path: String,
        /// What is wrong with it.
        error: solarpds_repo::RecordError,
    },
    /// Two files that were to be of one commit are of two: the repo was written to
    /// between them. See [`Store::compare_repo`](crate::Store::compare_repo).
    Changed,
    /// The repo here has records that the one that comes has not, or has otherwise. See
    /// [`Store::bring_repo`](crate::Store::bring_repo).
    OnlyHere {
        /// One of them.
        path: String,
        /// How many there are.
        records: u64,
    },
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportError::Store(e) => write!(f, "{e}"),
            ImportError::Car(e) => write!(f, "{e}"),
            ImportError::NoRoot => f.write_str("the CAR header lists no root"),
            ImportError::HashMismatch(cid) => write!(f, "block {cid} does not match its hash"),
            ImportError::MissingCommit(cid) => write!(f, "the commit {cid} is not in the file"),
            ImportError::Commit(e) => write!(f, "{e}"),
            ImportError::WrongDid { found } => {
                write!(f, "the repo belongs to {found}, not the account expected")
            }
            ImportError::Changed => f.write_str("the repo was written to while it was read"),
            ImportError::BadSignature => f.write_str("the commit's signature does not verify"),
            ImportError::RevOutOfRange => f.write_str("the commit's revision is out of range"),
            ImportError::AccountExists(did) => write!(f, "the store already has a repo for {did}"),
            ImportError::TooMuchRepetition => {
                f.write_str("the repo repeats records at too many paths to store safely")
            }
            ImportError::Tree(e) => write!(f, "{e}"),
            ImportError::InvalidPath(path) => write!(f, "{path:?} is not a valid repo path"),
            ImportError::MissingRecord { path, cid } => {
                write!(f, "record {path} ({cid}) is not in the file")
            }
            ImportError::Record { path, error } => write!(f, "record {path}: {error}"),
            ImportError::OnlyHere { path, records } => write!(
                f,
                "the repo here has {records} records that this one has not, or not like this: \
                 {path} is one"
            ),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<Error> for ImportError {
    fn from(e: Error) -> Self {
        ImportError::Store(e)
    }
}

impl From<rusqlite::Error> for ImportError {
    fn from(e: rusqlite::Error) -> Self {
        ImportError::Store(e.into())
    }
}

impl From<std::io::Error> for ImportError {
    fn from(e: std::io::Error) -> Self {
        ImportError::Store(Error::Io(e))
    }
}
