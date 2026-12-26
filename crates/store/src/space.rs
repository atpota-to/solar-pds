//! Spaces: the repos accounts here have in them, and the spaces whose
//! authority is an account here.
//!
//! A repo in a space is one account's records in one space. It is not signed
//! and has no tree: its head is a revision and the digest of a set hash over
//! its records, and what changed is kept in a log of operations. Nothing
//! about a space ever enters `event`, the log the public firehose is sent
//! from.
//!
//! The tables are a module's (see `schema`): the first thing that writes to a
//! space makes them, and every read asks first whether they are there.
//!
//! What is where: `repo` has a write and the head, `oplog` the log of
//! operations, `links` which records name which blobs, `rows` the numbers a
//! repo's rows go by, `told` what a space's host has heard, `keys` the keys
//! and what they sign. `read`, `archive`, `import`, `check` and `renew` are for
//! the repo's side besides. Of the authority's side `host` has the spaces
//! themselves, `members` the lists of members and what is published, `writers`
//! the sets of writers, `listeners` who asked to be told, and `meta` moving a
//! space. `same` is what a move knows of the one before it. `notices` is what is
//! owed to anybody, `revoked` which credentials no longer count, and `gone` what goes with an
//! account that is deleted.

mod archive;
mod check;
mod gone;
mod host;
mod import;
mod keys;
mod links;
mod listeners;
mod members;
mod meta;
mod notices;
mod oplog;
mod read;
mod renew;
mod repo;
mod revoked;
mod rows;
mod same;
mod schema;
mod told;
mod writers;

pub(crate) use gone::{leave_all, own_spaces_go, rows_go};
pub(crate) use keys::{keep_kem_key, keep_kem_key_or};
pub(crate) use listeners::Listening;
pub(crate) use revoked::Revoked;
pub(crate) use rows::let_others_in;
pub(crate) use schema::{MODULE, complete};

pub use check::{Checked, Fault, FaultAt};
pub use host::{MAX_SPACES, TELL_DELETED_MICROS};
pub use import::{ArchiveError, ArchiveHead, archive_head, archive_whole};
pub use keys::SpacesOff;
pub use listeners::{MAX_LISTENERS, MAX_LISTENERS_EACH, MAX_LISTENERS_UNNAMED};
pub use members::MAX_MEMBERS;
pub(crate) use meta::judge_from_now;
pub use meta::{CameFrom, OnList};
pub use read::SpaceSize;
pub use renew::Renewed;
pub use repo::{MAX_SPACE_RECORD, MAX_SPACE_WRITES, MAX_UNHEARD};
pub use revoked::MAX_REVOKED;
pub(crate) use same::none_to_follow;
pub use same::{ON_ITS_WAY, SameAt, Settings, archive_settings, nothing_written};
pub use told::Word;
pub use writers::{FarWriter, MAX_UNLISTED_WRITERS, MAX_WRITERS};

use crate::{Account, Error, WriteError};
use solarpds_drisl::Cid;
use solarpds_space::Policy;
use solarpds_space::meta::MetaError;
use solarpds_syntax::{RepoPath, Tid};
use std::fmt;

/// A repo in a space, at one revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceHead {
    /// The number the store has for the space.
    pub(crate) space: i64,
    /// The number the store has for the repo, which it keeps for good.
    pub(crate) repo: i64,
    /// The number the repo's rows go by, which it changes when all of them
    /// are replaced at once.
    pub(crate) rows: i64,
    /// The highest revision let go from its log of operations, if any was.
    pub(crate) floor: Option<Tid>,
    /// Its revision.
    pub rev: Tid,
    /// The digest of its records: the SHA-256 of their set hash.
    pub data: [u8; 32],
}

impl SpaceHead {
    /// Whether nothing has been written in the repo since it was taken in as a whole, was
    /// emptied, or was given a new revision with nothing changed: see
    /// [`Store::space_renew`]. What is in it is from before the time of its revision then.
    ///
    /// [`Store::space_renew`]: crate::Store::space_renew
    pub fn is_untouched(&self) -> bool {
        self.floor == Some(self.rev)
    }
}

/// One change to a record in a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceWrite<'a> {
    /// A new record, where there is none.
    Create {
        /// Where it goes.
        path: RepoPath<'a>,
        /// The record, as canonical DRISL.
        record: &'a [u8],
    },
    /// A record in place of the one there.
    Update {
        /// Where it goes.
        path: RepoPath<'a>,
        /// The record, as canonical DRISL.
        record: &'a [u8],
    },
    /// A record, whether or not there is one.
    Put {
        /// Where it goes.
        path: RepoPath<'a>,
        /// The record, as canonical DRISL.
        record: &'a [u8],
    },
    /// No record where there is one.
    Delete {
        /// Where it was.
        path: RepoPath<'a>,
        /// Whether it is as well if there is none, which is then no change.
        or_nothing: bool,
    },
}

impl<'a> SpaceWrite<'a> {
    /// The record's place.
    pub fn path(&self) -> RepoPath<'a> {
        match *self {
            SpaceWrite::Create { path, .. }
            | SpaceWrite::Update { path, .. }
            | SpaceWrite::Put { path, .. }
            | SpaceWrite::Delete { path, .. } => path,
        }
    }

    /// The record that is to be there.
    pub(crate) fn record(&self) -> Option<&'a [u8]> {
        match *self {
            SpaceWrite::Create { record, .. }
            | SpaceWrite::Update { record, .. }
            | SpaceWrite::Put { record, .. } => Some(record),
            SpaceWrite::Delete { .. } => None,
        }
    }
}

/// What a commit to a repo in a space did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceCommitted {
    /// The number [`Owed`] has for the repo.
    pub repo: i64,
    /// The new revision.
    pub rev: Tid,
    /// The new digest.
    pub data: [u8; 32],
    /// The CID of each record written, in the order of the writes; `None` for
    /// a delete. Empty for [`Store::space_clear`](crate::Store::space_clear).
    pub cids: Vec<Option<Cid>>,
    /// The space's own step, if its authority is here and has taken it.
    pub step: Option<SpaceStep>,
    /// Whether nobody has still to be told: the space's authority is here and
    /// has taken it, or refused it.
    pub told: bool,
    /// Whether the account had nothing in the space before this and has
    /// something now, as whoever joins a space has, also for the second time.
    /// An import says it only of a repo that it made.
    pub first: bool,
}

/// A step of a space's own revision, which counts what happens to its set of
/// writers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceStep {
    /// The revision it is at now.
    pub rev: Tid,
    /// The one before, if there was one. Somebody who has not seen that one
    /// has missed something.
    pub prev: Option<Tid>,
}

/// What there can be too many of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    /// Writes in one commit: [`MAX_SPACE_WRITES`].
    Writes,
    /// Repos in spaces elsewhere whose hosts have never taken word of them:
    /// [`MAX_UNHEARD`].
    Unheard,
    /// Writers of one space: [`MAX_WRITERS`] and [`MAX_UNLISTED_WRITERS`].
    Writers,
    /// Spaces one account is the authority of: [`MAX_SPACES`].
    Spaces,
    /// Members of one space: [`MAX_MEMBERS`].
    Members,
    /// Services that are told of what happens in one space:
    /// [`MAX_LISTENERS`], [`MAX_LISTENERS_UNNAMED`] and
    /// [`MAX_LISTENERS_EACH`].
    Listeners,
    /// Credentials taken back for one space: [`MAX_REVOKED`].
    Revoked,
}

/// Why something to do with a space was refused. Nothing is kept of what was
/// refused.
#[derive(Debug)]
pub enum SpaceError {
    /// There is no such space here.
    NoSpace,
    /// There was, and its authority has deleted it. Only a service that asks to
    /// be told what happens in it hears so from here. To everything else there
    /// is no such space, and [`Store::space_tells_deleted`] says who else may
    /// be told.
    ///
    /// [`Store::space_tells_deleted`]: crate::Store::space_tells_deleted
    Deleted,
    /// The write at this position is to a record that is not there.
    NoRecord(usize),
    /// The write at this position makes a record where there is one.
    RecordExists(usize),
    /// The authority has a space of that type and key.
    SpaceExists,
    /// The account is not the space's authority.
    NotTheAuthority,
    /// The space's policy has no such thing, as a personal space has no list
    /// of members.
    PolicyMismatch,
    /// The account's spaces are not on: see
    /// [`Store::spaces_on`](crate::Store::spaces_on).
    SpacesOff,
    /// A revision is too far ahead of the clock.
    FutureRev,
    /// The caller may not delete records of this collection.
    NotAllowed(String),
    /// The write at this position is to a collection only the server itself
    /// writes, from what a space's authority has set.
    Reserved(usize),
    /// There would be too many of something.
    TooMany(Bound),
    /// An archive cannot be taken in.
    Archive(ArchiveError),
    /// The repo was written to here while an archive was being taken in for it,
    /// or the archive was so long in coming that what had come was cleared
    /// away. It may well do the next time.
    Overtaken,
    /// The space's policy does not let the account write in it.
    MayNotWrite,
    /// The space's policy leaves it to an app who may write, and that app has
    /// not been asked, or was asked under a policy that is no longer the
    /// space's.
    NotJudged,
    /// A DID that nobody can be looked up by, and which could not be published
    /// or moved with the space, so that it cannot be a member's.
    BadMember(String),
    /// An archive of a space's state is of another space than this one.
    OtherSpace,
    /// An archive of a space's state cannot be taken.
    Meta(MetaError),
    /// A write was refused for what would refuse it in a public repo: the
    /// record is not one, a blob it names is not here, the account is not
    /// active.
    Write(WriteError),
    /// The store failed.
    Store(Error),
}

impl fmt::Display for SpaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpaceError::NoSpace => f.write_str("there is no such space here"),
            SpaceError::Deleted => f.write_str("the space has been deleted"),
            SpaceError::NoRecord(i) => write!(f, "write {i}: there is no record there"),
            SpaceError::RecordExists(i) => write!(f, "write {i}: there is a record there already"),
            SpaceError::SpaceExists => f.write_str("the space exists already"),
            SpaceError::NotTheAuthority => f.write_str("the account is not the space's authority"),
            SpaceError::PolicyMismatch => f.write_str("the space's policy has no such thing"),
            SpaceError::SpacesOff => f.write_str(
                "spaces are not on for this account: its DID document does not name the key its \
                 repos in spaces are read with. The server's owner can put that right with \
                 `solarpds spaces on`",
            ),
            SpaceError::FutureRev => f.write_str("the revision is too far ahead of the clock"),
            SpaceError::NotAllowed(collection) => {
                write!(f, "records of {collection} may not be deleted by this app")
            }
            SpaceError::Reserved(i) => write!(
                f,
                "write {i}: only the server writes to this collection, from what the space's \
                 authority has set"
            ),
            SpaceError::TooMany(Bound::Writes) => {
                write!(f, "a commit can have at most {MAX_SPACE_WRITES} writes")
            }
            SpaceError::TooMany(Bound::Unheard) => write!(
                f,
                "the account has {MAX_UNHEARD} repos in spaces whose hosts have never answered, \
                 and can have no more until one of them does"
            ),
            SpaceError::TooMany(Bound::Writers) => {
                f.write_str("the space has as many writers as are kept")
            }
            SpaceError::TooMany(Bound::Spaces) => {
                f.write_str("the account has as many spaces as it can have")
            }
            SpaceError::TooMany(Bound::Members) => {
                f.write_str("the space has as many members as it can have")
            }
            SpaceError::TooMany(Bound::Listeners) => {
                f.write_str("the space has as many services to tell as it can have")
            }
            SpaceError::TooMany(Bound::Revoked) => {
                f.write_str("the space has as many credentials taken back as are kept")
            }
            SpaceError::Archive(e) => write!(f, "{e}"),
            SpaceError::Overtaken => f.write_str(
                "the repo was written to here while the archive was being taken in, or the archive \
                 took too long to come: nothing was taken from it",
            ),
            SpaceError::MayNotWrite => {
                f.write_str("the space's policy does not let the account write in it")
            }
            SpaceError::NotJudged => f.write_str(
                "the app that says who may write in the space has not been asked under the policy \
                 the space has now",
            ),
            SpaceError::BadMember(did) => {
                write!(f, "{did} is not a DID that somebody in a space can have")
            }
            SpaceError::OtherSpace => f.write_str("the archive is of another space"),
            SpaceError::Meta(e) => write!(f, "{e}"),
            SpaceError::Write(e) => write!(f, "{e}"),
            SpaceError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SpaceError {}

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

impl From<WriteError> for SpaceError {
    fn from(e: WriteError) -> Self {
        match e {
            WriteError::Store(e) => SpaceError::Store(e),
            other => SpaceError::Write(other),
        }
    }
}

/// How a space whose authority is here stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It is there, under this policy.
    Live(Policy),
    /// Its authority has deleted it.
    Deleted {
        /// When, in microseconds since 1970.
        at_micros: u64,
        /// Whether its policy was the personal one: then only the authority
        /// is told that there ever was such a space.
        personal: bool,
    },
}

/// A space whose authority is an account here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hosted {
    /// The number the store has for the space.
    pub(crate) id: i64,
    /// Its authority.
    pub account: Account,
    /// Its reference, `at:space/` and all.
    pub uri: String,
    /// Its policy, if it is still there.
    pub standing: Standing,
    /// Its own revision: `None` until its set of writers has first changed.
    /// Kept when it is deleted, so that one made again goes on from it.
    pub rev: Option<Tid>,
}

impl Hosted {
    /// Its policy, unless it has been deleted.
    pub fn policy(&self) -> Option<&Policy> {
        match &self.standing {
            Standing::Live(policy) => Some(policy),
            Standing::Deleted { .. } => None,
        }
    }
}

/// What a change by the authority did: to its own repo, and to the writers.
/// Each is a step of the space's own revision, which those who listen are to
/// be told of: first those of the writers taken out, in this order, and then
/// that of the commit.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Changed {
    /// The commit to the authority's own repo, for the records its policy and
    /// its members are published as.
    pub repo: Option<SpaceCommitted>,
    /// The writers it took out, each with the space's step.
    pub removed: Vec<(String, SpaceStep)>,
}

/// One of a space's writers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writer {
    /// Whose repo it is.
    pub did: String,
    /// The repo's revision, as its host last said.
    pub repo_rev: Tid,
    /// The repo's digest at that revision.
    pub data: [u8; 32],
    /// The space's revision when it heard.
    pub space_rev: Tid,
    /// Whether the authority has since taken the writer out.
    pub removed: bool,
}

/// A service that asks to be told of what happens in a space.
#[derive(Debug, Clone, Copy)]
pub struct Listener<'a> {
    /// Where it is told.
    pub endpoint: &'a str,
    /// The secret by which it knows what it is told for its own.
    pub token: &'a str,
    /// Who registered it: the DID of the delegation token it came with, or
    /// the network it came from.
    pub who: &'a str,
    /// When the credential it was last given ends.
    pub expires_micros: u64,
}

/// A service that is told of what happens in a space just now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveListener {
    /// See [`Listener::endpoint`].
    pub endpoint: String,
    /// See [`Listener::token`].
    pub token: String,
    /// When its registration ends, in microseconds. That changes with every
    /// renewal, so it tells whether the service has been heard from since.
    pub expires_micros: u64,
    /// Whether whoever it was registered for is known in the space, or somebody
    /// else is for whom its registration was renewed and is good still: see
    /// [`Store::space_knows`](crate::Store::space_knows).
    pub is_known: bool,
}

/// An operation in a repo's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceOp {
    /// The revision it made, which all of one commit share.
    pub rev: Tid,
    /// Its position in that commit.
    pub idx: u32,
    /// The record's path.
    pub path: String,
    /// The record's CID now; `None` if it was deleted.
    pub cid: Option<Cid>,
    /// Its CID before; `None` if there was none.
    pub prev: Option<Cid>,
}

/// One thing that is owed.
///
/// `owed_since` and `tries` say how often it has failed so far. How long to
/// wait before the next try is for whoever tries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owed {
    /// Word of a repo's head to its space's host.
    Repo {
        /// The store's number for the repo.
        repo: i64,
        /// The space.
        space: String,
        /// Whose repo it is.
        did: String,
        /// The head's revision.
        rev: Tid,
        /// The head's digest.
        data: [u8; 32],
        /// When trying first failed, by the clock, if it has.
        owed_since: Option<u64>,
        /// How many tries have failed.
        tries: u32,
    },
    /// A repo's head that the space's own half has still to take, which is in
    /// this store too: nobody is sent a notice of it. The commit could not
    /// settle it, because the policy leaves it to an app who may write, or
    /// because the space has only come here since.
    ///
    /// It is to be judged as a notice coming in is: the app is asked if the
    /// policy says so, and [`Store::space_wrote`](crate::Store::space_wrote)
    /// takes the head or refuses it. Either way [`Outcome::Told`] follows, or
    /// [`Outcome::Again`] if the app does not answer.
    Judge {
        /// The store's number for the repo.
        repo: i64,
        /// The space.
        space: String,
        /// Whose repo it is.
        did: String,
        /// The head's revision.
        rev: Tid,
        /// The head's digest.
        data: [u8; 32],
        /// When trying first failed, by the clock, if it has.
        owed_since: Option<u64>,
        /// How many tries have failed.
        tries: u32,
    },
    /// Word to a listener, of the end of its registration or of the space.
    Listener {
        /// The store's number for the listener.
        row: i64,
        /// The space.
        space: String,
        /// The space's authority, who tells it.
        authority: String,
        /// Where it is told.
        endpoint: String,
        /// The secret it is told with.
        token: String,
        /// Whether it is the space that has ended.
        deleted: bool,
        /// The space's revision, which word of the end of a registration
        /// says.
        space_rev: Option<Tid>,
        /// When it was first owed, by the clock.
        owed_since: Option<u64>,
        /// How many tries have failed.
        tries: u32,
    },
}

/// What came of trying to tell somebody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// It was taken.
    Told,
    /// It was refused for good. For a repo that comes to the same as `Told`; a
    /// listener is not told of anything again.
    Refused,
    /// It may be taken later. After enough of these, over long enough, it is
    /// given up.
    Again,
    /// The same, so soon after the server started or woke that its own way out
    /// may not be there yet. That counts as a try, and nobody is given up on for
    /// it: what is owed for a week may have been tried on the first day alone.
    TooSoon,
    /// It has been tried for long enough.
    GivenUp,
}
