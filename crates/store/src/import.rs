//! Taking in a whole repo from a CAR file.

use crate::schema::CACHE_KIB;
use crate::{Account, Error, ImportError, Store, rev_value};
use rusqlite::Connection;
use solarpds_drisl::{Cid, validate};
use solarpds_mst::{BlockStore, Visit, WalkOptions, walk};
use solarpds_repo::{CarItem, CarStream, CarStreamError, Commit, PublicKey};
use solarpds_syntax::RepoPath;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The largest block an import accepts, in bytes. The atproto guidance is a
/// megabyte for a record; tree nodes and commits are far smaller.
pub const MAX_BLOCK_LEN: usize = 2 * 1024 * 1024;

/// How an import should be checked.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions<'a> {
    /// The account the repo must belong to, if the caller knows.
    pub expect_did: Option<&'a str>,
    /// The key the commit must be signed with, if the caller has it. It
    /// should come from the account's DID document.
    pub key: Option<&'a PublicKey>,
    /// The latest revision time to accept, in microseconds since the Unix
    /// epoch: the caller's clock plus whatever leeway it allows. A repo whose
    /// revision is later than this is refused.
    pub latest_rev_micros: Option<u64>,
}

/// What an import took in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    /// The account as it now stands in the store.
    pub account: Account,
    /// Tree nodes stored.
    pub nodes: u64,
    /// Records stored.
    pub records: u64,
    /// Blocks that were in the file but are not part of the repo. They are
    /// dropped.
    pub unused_blocks: u64,
}

/// Where an import keeps blocks until it knows what each one is.
pub(crate) fn staging_path(store: &Path) -> PathBuf {
    let mut name = store.as_os_str().to_owned();
    name.push(".import");
    PathBuf::from(name)
}

/// A scratch database attached for the length of one import, and removed
/// afterwards whatever happens.
///
/// Blocks arrive in any order, and nothing says which are tree nodes and
/// which are records until the tree has been walked from the commit. So
/// they are parked here first. It is a file, so parking a large repo costs
/// disk and not memory, and it has no journal, so parking is cheap.
struct Staging<'c> {
    conn: &'c Connection,
    path: PathBuf,
}

impl<'c> Staging<'c> {
    fn attach(conn: &'c Connection, store: &Path) -> Result<Self, Error> {
        let path = staging_path(store);
        let _ = std::fs::remove_file(&path);
        conn.execute("ATTACH DATABASE ?1 AS staging", [path.to_string_lossy()])?;
        let staging = Staging { conn, path };
        conn.pragma_update(Some("staging"), "journal_mode", "OFF")?;
        conn.pragma_update(Some("staging"), "synchronous", "OFF")?;
        conn.pragma_update(Some("staging"), "cache_size", -CACHE_KIB)?;
        conn.execute_batch(
            "CREATE TABLE staging.block (cid BLOB PRIMARY KEY, bytes BLOB NOT NULL) STRICT, WITHOUT ROWID",
        )?;
        Ok(staging)
    }
}

impl Drop for Staging<'_> {
    fn drop(&mut self) {
        let _ = self.conn.execute_batch("DETACH DATABASE staging");
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The parked blocks, as something the tree walker can read from.
struct Parked<'c> {
    stmt: rusqlite::Statement<'c>,
}

impl BlockStore for Parked<'_> {
    type Error = rusqlite::Error;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, rusqlite::Error> {
        buf.clear();
        let mut rows = self.stmt.query([cid.as_bytes().as_slice()])?;
        match rows.next()? {
            Some(row) => {
                buf.extend_from_slice(row.get_ref(0)?.as_blob()?);
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

const SELECT_PARKED: &str = "SELECT bytes FROM staging.block WHERE cid = ?1";

impl Store {
    /// Reads a repo export from `input` and stores it as a new account.
    ///
    /// Everything is checked before anything is kept: each block against its
    /// hash, the commit, the tree's whole structure, every path, and every
    /// record against the strict decoder. If any check fails the store is
    /// left exactly as it was.
    ///
    /// Blocks in the file that are not part of the repo are dropped.
    ///
    /// Memory use does not depend on the size of the repo: the input is read
    /// in pieces, blocks wait on disk, and the tree is walked one path at a
    /// time.
    pub fn import_repo(
        &mut self,
        input: &mut dyn Read,
        options: &ImportOptions<'_>,
    ) -> Result<ImportReport, ImportError> {
        let staging = Staging::attach(&self.conn, &self.path)?;
        let result = import(&self.conn, input, options);
        drop(staging);
        result
    }
}

/// Parks every block of the input, checking each against its hash. Returns
/// the first root in the header and how many distinct blocks were parked.
fn park(conn: &Connection, input: &mut dyn Read) -> Result<(Cid, u64), ImportError> {
    let tx = conn.unchecked_transaction()?;
    let mut root: Option<Cid> = None;
    let mut parked = 0u64;
    {
        let mut insert =
            tx.prepare("INSERT OR IGNORE INTO staging.block (cid, bytes) VALUES (?1, ?2)")?;
        let mut stream = CarStream::new(MAX_BLOCK_LEN + Cid::LEN);
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = input.read(&mut chunk)?;
            let Some(piece) = chunk.get(..n).filter(|p| !p.is_empty()) else {
                break;
            };
            let pushed = stream.push(piece, |item| -> Result<(), ImportError> {
                match item {
                    CarItem::Header { roots } => root = roots.first().copied(),
                    CarItem::Block { cid, data } => {
                        if !cid.matches(data) {
                            return Err(ImportError::HashMismatch(cid));
                        }
                        // A block that appears twice is kept once.
                        parked += insert.execute((cid.as_bytes().as_slice(), data))? as u64;
                    }
                }
                Ok(())
            });
            match pushed {
                Ok(()) => {}
                Err(CarStreamError::Car(e)) => return Err(ImportError::Car(e)),
                Err(CarStreamError::Handler(e)) => return Err(e),
            }
        }
        stream.finish().map_err(ImportError::Car)?;
    }
    tx.commit()?;
    Ok((root.ok_or(ImportError::NoRoot)?, parked))
}

fn import(
    conn: &Connection,
    input: &mut dyn Read,
    options: &ImportOptions<'_>,
) -> Result<ImportReport, ImportError> {
    let (root, parked) = park(conn, input)?;

    // The commit.
    let mut scratch = Vec::new();
    let mut lookup = Parked {
        stmt: conn.prepare(SELECT_PARKED)?,
    };
    if !lookup.get(&root, &mut scratch)? {
        return Err(ImportError::MissingCommit(root));
    }
    let commit = Commit::decode(&scratch).map_err(ImportError::Commit)?;
    if options.expect_did.is_some_and(|did| did != commit.did) {
        return Err(ImportError::WrongDid { found: commit.did });
    }
    if let Some(key) = options.key
        && commit.verify(key).is_err()
    {
        return Err(ImportError::BadSignature);
    }
    let rev = rev_value(commit.rev).ok_or(ImportError::RevOutOfRange)?;
    if options
        .latest_rev_micros
        .is_some_and(|latest| commit.rev.timestamp_micros() > latest)
    {
        return Err(ImportError::RevOutOfRange);
    }

    // From here on, one transaction: all of the repo or none of it.
    let tx = conn.unchecked_transaction()?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM account WHERE did = ?1)",
        [&commit.did],
        |row| row.get(0),
    )?;
    if exists {
        return Err(ImportError::AccountExists(commit.did));
    }
    tx.execute(
        "INSERT INTO account (did, commit_cid, commit_bytes, rev, data_cid) VALUES (?1, ?2, ?3, ?4, ?5)",
        (
            &commit.did,
            root.as_bytes().as_slice(),
            &scratch,
            rev,
            commit.data.as_bytes().as_slice(),
        ),
    )?;
    let account = tx.last_insert_rowid();

    let (mut nodes, mut records) = (0u64, 0u64);
    let mut failure: Option<ImportError> = None;
    {
        let mut tree = Parked {
            stmt: tx.prepare(SELECT_PARKED)?,
        };
        let mut put_node =
            tx.prepare("INSERT INTO node (account, cid, bytes, rev) VALUES (?1, ?2, ?3, ?4)")?;
        let mut put_record = tx.prepare(
            "INSERT INTO record (account, collection, rkey, cid, bytes, rev) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        // Each block was checked against its hash when it was parked.
        let options = WalkOptions {
            check_hashes: false,
        };
        let walked = walk(&mut tree, &commit.data, options, |visit| {
            let step = (|| -> Result<(), ImportError> {
                match visit {
                    Visit::Node { cid, bytes, .. } => {
                        put_node.execute((account, cid.as_bytes().as_slice(), bytes, rev))?;
                        nodes += 1;
                    }
                    Visit::Leaf { key, value } => {
                        let path = core::str::from_utf8(key)
                            .ok()
                            .and_then(|p| RepoPath::new(p).ok())
                            .ok_or_else(|| {
                                ImportError::InvalidPath(String::from_utf8_lossy(key).into_owned())
                            })?;
                        if !lookup.get(value, &mut scratch)? {
                            return Err(ImportError::MissingRecord {
                                path: path.as_str().to_owned(),
                                cid: *value,
                            });
                        }
                        validate(&scratch).map_err(|error| ImportError::Record {
                            path: path.as_str().to_owned(),
                            error,
                        })?;
                        put_record.execute((
                            account,
                            path.collection(),
                            path.rkey(),
                            value.as_bytes().as_slice(),
                            &scratch,
                            rev,
                        ))?;
                        records += 1;
                    }
                }
                Ok(())
            })();
            match step {
                Ok(()) => true,
                Err(e) => {
                    failure = Some(e);
                    false
                }
            }
        });
        if let Some(e) = failure {
            return Err(e);
        }
        walked.map_err(|e| ImportError::Tree(e.to_string()))?;
    }
    drop(lookup);
    tx.commit()?;

    // How many distinct blocks the repo used: the commit, each node, and
    // each record, where a record at two paths is still one block.
    let distinct_records: i64 = conn.query_row(
        "SELECT count(DISTINCT cid) FROM record WHERE account = ?1",
        [account],
        |row| row.get(0),
    )?;
    let used = 1 + nodes + u64::try_from(distinct_records).unwrap_or(0);
    Ok(ImportReport {
        account: Account {
            id: account,
            did: commit.did,
            commit: root,
            rev: commit.rev,
            data: commit.data,
        },
        nodes,
        records,
        unused_blocks: parked.saturating_sub(used),
    })
}
