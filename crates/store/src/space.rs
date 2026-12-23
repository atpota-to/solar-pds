//! Spaces (signatures of lane 0; the bodies are lanes B1 and B2).

mod host;
mod repo;

use crate::{Account, BlobError, BlobInfo, Error, Record, Store};
use rusqlite::{Connection, OptionalExtension, Transaction};
use solarpds_drisl::Cid;
use solarpds_repo::PublicKey;
use solarpds_space::{Kind, Member, Policy};
use solarpds_syntax::{Did, Nsid, RepoPath, SpaceRef, Tid};
use std::io::Read;

/// The module's name in the `module` table, and the version of its tables.
pub(crate) const MODULE: (&str, i64) = ("space", 1);

/// Whether the tables are there. Every read asks, and finds nothing if not.
pub(crate) fn present(conn: &Connection) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'space'")?
        .query_row([], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Makes them, in the transaction of the first thing that writes.
pub(crate) fn ensure(tx: &Transaction<'_>) -> Result<(), Error> {
    let _ = (present(tx)?, MODULE);
    Ok(())
}

/// A repo in a space, at one revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceHead {
    pub(crate) space: i64,
    pub(crate) repo: i64,
    pub rev: Tid,
    pub data: [u8; 32],
}

#[derive(Debug, Clone, Copy)]
pub enum SpaceWrite<'a> {
    Create {
        path: RepoPath<'a>,
        record: &'a [u8],
    },
    Update {
        path: RepoPath<'a>,
        record: &'a [u8],
    },
    Put {
        path: RepoPath<'a>,
        record: &'a [u8],
    },
    Delete {
        path: RepoPath<'a>,
        or_nothing: bool,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceCommitted {
    pub rev: Tid,
    pub data: [u8; 32],
    pub cids: Vec<Option<Cid>>,
    pub step: Option<SpaceStep>,
    pub told: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceStep {
    pub rev: Tid,
    pub prev: Option<Tid>,
}
#[derive(Debug)]
pub enum SpaceError {
    NoSpace,
    Deleted,
    NoRecord,
    RecordExists,
    SpaceExists,
    NotTheAuthority,
    PolicyMismatch,
    SpacesOff,
    FutureRev,
    TooMany,
    Reserved,
    Blob(BlobError),
    Store(Error),
}
impl From<Error> for SpaceError {
    fn from(e: Error) -> Self {
        SpaceError::Store(e)
    }
}
impl From<rusqlite::Error> for SpaceError {
    fn from(e: rusqlite::Error) -> Self {
        SpaceError::Store(Error::Sqlite(e))
    }
}

/// A space whose authority is an account here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hosted {
    pub(crate) id: i64,
    pub account: Account,
    pub uri: String,
    pub policy: Policy,
    pub rev: Option<Tid>,
    pub deleted: bool,
}
/// What a change by the authority did: to its own repo, and to the writers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Changed {
    pub repo: Option<SpaceCommitted>,
    pub removed: Vec<(String, SpaceStep)>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writer {
    pub did: String,
    pub repo_rev: Tid,
    pub data: [u8; 32],
    pub space_rev: Tid,
}
#[derive(Debug, Clone, Copy)]
pub struct Listener<'a> {
    pub endpoint: &'a str,
    pub token: &'a str,
    pub expires_micros: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceOp {
    pub rev: Tid,
    pub idx: u32,
    pub path: String,
    pub cid: Option<Cid>,
    pub prev: Option<Cid>,
}

/// One thing that is owed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owed {
    /// Word of a repo's head to its space's host.
    Repo {
        repo: i64,
        space: String,
        did: String,
        rev: Tid,
        data: [u8; 32],
    },
    /// Word to a listener, of the end of its registration or of the space.
    Listener {
        row: i64,
        space: String,
        authority: String,
        endpoint: String,
        token: String,
        deleted: bool,
        spent_secs: u64,
    },
}
/// What came of trying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Told,
    Refused,
    Again { spent_secs: u64 },
    GivenUp,
}

impl Store {
    // ── B1: the repo's half (space/{schema,repo,read,export,keys}.rs) ──
    pub fn space_write(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        writes: &[SpaceWrite<'_>],
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        let tx = Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        ensure(&tx)?;
        let mut done = repo::commit_in(&tx, account, space, writes, now_micros)?;
        if let Some(done) = &mut done {
            done.step =
                host::note_writer(&tx, space, &account.did, done.rev, &done.data, now_micros)?;
            done.told = done.step.is_some();
        }
        tx.commit()?;
        self.announce();
        Ok(done)
    }
    pub fn space_clear(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        may_delete: &dyn Fn(Nsid<'_>) -> bool,
        now_micros: u64,
    ) -> Result<Option<SpaceCommitted>, SpaceError> {
        let _ = (account, space, may_delete, now_micros);
        Err(SpaceError::NoSpace)
    }
    pub fn space_head(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<Option<SpaceHead>, Error> {
        let _ = (account, space);
        present(&self.conn)?;
        Ok(None)
    }
    pub fn space_record(
        &self,
        head: &SpaceHead,
        path: RepoPath<'_>,
    ) -> Result<Option<Record>, Error> {
        let _ = (head, path);
        Ok(None)
    }
    pub fn space_records(
        &self,
        head: &SpaceHead,
        collection: Option<Nsid<'_>>,
        before: Option<&str>,
        reverse: bool,
        each: &mut dyn FnMut(&str, &Cid, &[u8]) -> bool,
    ) -> Result<(), Error> {
        let _ = (head, collection, before, reverse, each);
        Ok(())
    }
    pub fn space_ops(
        &self,
        head: &SpaceHead,
        after: Option<(Tid, u32)>,
        each: &mut dyn FnMut(SpaceOp) -> bool,
    ) -> Result<bool, Error> {
        let _ = (head, after, each);
        Ok(false)
    }
    /// Writes the whole repo as an archive, and says how long it came out.
    /// One read transaction: over a connection of its own if it is large.
    pub fn space_archive(
        &self,
        head: &SpaceHead,
        meta: &[u8],
        out: &mut dyn std::io::Write,
    ) -> Result<u64, Error> {
        let _ = (head, meta, out);
        Ok(0)
    }
    pub fn space_blob(&self, head: &SpaceHead, cid: &Cid) -> Result<Option<BlobInfo>, Error> {
        let _ = (head, cid);
        Ok(None)
    }
    pub fn spaces_of(
        &self,
        account: &Account,
        kind: Option<Nsid<'_>>,
        after: Option<&str>,
        each: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), Error> {
        let _ = (account, kind, after, each);
        Ok(())
    }
    pub fn space_missing_blobs(
        &self,
        account: &Account,
        each: &mut dyn FnMut(&Cid, &str),
    ) -> Result<(), Error> {
        let _ = (account, each);
        Ok(())
    }
    pub fn kem_key(&self, account: &Account) -> Result<Option<[u8; 32]>, Error> {
        let _ = account;
        Ok(None)
    }
    pub fn set_kem_key(&self, account: &Account, key: &[u8; 32]) -> Result<(), Error> {
        let _ = (account, key);
        self.check_private()
    }
    /// Whether the account has a KEM key and its stored document names it.
    pub fn spaces_on(&self, account: &Account) -> Result<bool, Error> {
        let _ = account;
        Ok(false)
    }
    /// A token of one of the two kinds, signed with the account's key, which
    /// never leaves the store. `None` if it holds none.
    pub fn space_sign(
        &self,
        account: &Account,
        kind: Kind,
        claims: &[u8],
    ) -> Result<Option<String>, Error> {
        let _ = kind;
        self.sign_service_token(account, claims)
    }
    /// Takes an archive in. On a connection of its own: see the plan.
    pub fn space_import_repo(
        &mut self,
        account: &Account,
        space: SpaceRef<'_>,
        input: &mut dyn Read,
        now_micros: u64,
    ) -> Result<SpaceCommitted, SpaceError> {
        let _ = (account, space, input, now_micros);
        Err(SpaceError::NoSpace)
    }
    pub fn space_newest_micros(&self) -> Result<Option<u64>, Error> {
        Ok(None)
    }

    // ── B2: the authority's half (space/{host,notices}.rs) ──
    pub fn hosted_space(&self, space: SpaceRef<'_>) -> Result<Option<Hosted>, Error> {
        let _ = space;
        Ok(None)
    }
    pub fn space_create(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        policy: &Policy,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (account, space, policy, now_micros);
        Err(SpaceError::NoSpace)
    }
    pub fn space_update(
        &self,
        space: &Hosted,
        policy: &Policy,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (space, policy, now_micros);
        Err(SpaceError::NoSpace)
    }
    pub fn space_delete(&self, space: &Hosted, now_micros: u64) -> Result<(), SpaceError> {
        let _ = (space, now_micros);
        Err(SpaceError::NoSpace)
    }
    pub fn space_members_put(
        &self,
        space: &Hosted,
        members: &[(Did<'_>, Member)],
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (space, members, now_micros);
        Err(SpaceError::NoSpace)
    }
    pub fn space_members_remove(
        &self,
        space: &Hosted,
        members: &[Did<'_>],
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (space, members, now_micros);
        Err(SpaceError::NoSpace)
    }
    pub fn space_member(&self, space: &Hosted, did: Did<'_>) -> Result<Option<Member>, Error> {
        let _ = (space, did);
        Ok(None)
    }
    pub fn space_members(
        &self,
        space: &Hosted,
        after: Option<&str>,
        each: &mut dyn FnMut(&str, Member) -> bool,
    ) -> Result<(), Error> {
        let _ = (space, after, each);
        Ok(())
    }
    pub fn space_writer_remove(
        &self,
        space: &Hosted,
        did: Did<'_>,
        now_micros: u64,
    ) -> Result<Option<SpaceStep>, SpaceError> {
        let _ = (space, did, now_micros);
        Ok(None)
    }
    /// A notice that was accepted. `judged` is the policy the answer was
    /// about, when a managing app gave it.
    pub fn space_wrote(
        &self,
        space: &Hosted,
        judged: Option<&Policy>,
        did: Did<'_>,
        rev: Tid,
        data: &[u8; 32],
        now_micros: u64,
    ) -> Result<Option<SpaceStep>, SpaceError> {
        let _ = (space, judged, did, rev, data, now_micros);
        Ok(None)
    }
    pub fn space_writers(
        &self,
        space: &Hosted,
        after: Option<Tid>,
        each: &mut dyn FnMut(Writer) -> bool,
    ) -> Result<(), Error> {
        let _ = (space, after, each);
        Ok(())
    }
    pub fn space_listen(
        &self,
        space: &Hosted,
        listener: Listener<'_>,
        now_micros: u64,
    ) -> Result<Option<Tid>, SpaceError> {
        let _ = (space, listener, now_micros);
        Ok(None)
    }
    pub fn space_listeners(
        &self,
        space: &str,
        now_micros: u64,
    ) -> Result<Vec<(String, String)>, Error> {
        let _ = (space, now_micros);
        Ok(Vec::new())
    }
    pub fn space_revoke(
        &self,
        space: &str,
        jtis: &[&str],
        until_micros: u64,
    ) -> Result<(), SpaceError> {
        let _ = (space, jtis, until_micros);
        Ok(())
    }
    pub fn space_is_revoked(&self, space: &str, jti: &str) -> Result<bool, Error> {
        let _ = (space, jti);
        Ok(false)
    }
    pub fn space_meta_export(&self, space: &Hosted) -> Result<Vec<u8>, SpaceError> {
        let _ = space;
        Err(SpaceError::NoSpace)
    }
    pub fn space_meta_import(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        archive: &[u8],
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        let _ = (account, space, archive, now_micros);
        Err(SpaceError::NoSpace)
    }
    /// What is owed by accounts that are active, while the power state lets
    /// it be sent; nothing otherwise.
    pub fn space_owed(&self, most: usize) -> Result<Vec<Owed>, Error> {
        let _ = most;
        present(&self.conn)?;
        Ok(Vec::new())
    }
    pub fn space_outcome(
        &self,
        owed: &Owed,
        outcome: Outcome,
        now_micros: u64,
    ) -> Result<(), Error> {
        let _ = (owed, outcome, now_micros);
        Ok(())
    }

    /// Whose key it is, for a caller that has an account's DID.
    pub fn account_key(&self, did: Did<'_>) -> Result<Option<PublicKey>, Error> {
        match self.account(did.as_str())? {
            Some(account) => self.service_token_key(&account),
            None => Ok(None),
        }
    }
}
