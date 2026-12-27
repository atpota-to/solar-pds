//! A space's own state as it moves with the account that is its authority: its
//! policy, its members, and what is known of those who write in it.
//!
//! It is a STAR archive (see [`crate::star`]) in three sections, in this order:
//!
//! 1. The policy, under the key `policy`, once.
//! 2. What the policy keeps besides. Of the policies known here only the one
//!    with a list of members keeps anything: each member, under
//!    `com.atproto.memberspace.member/{did}`, as the record that they would be
//!    published as.
//! 3. Each writer, under `writer/{did}`: how far their repo was when they last
//!    said so, and the revision of the space's that this had.
//!
//! The keys go up inside a section, by their bytes. The sections themselves are
//! not in that order.
//!
//! A member's key is made as [`crate::member_rkey`] makes it, with a plain
//! colon before a port, and a writer's is the DID as it is. So the order of
//! members is not quite that of their DIDs: whoever writes sorts them by
//! [`crate::member_rkey`], and writers by the DID.
//!
//! Something under a key that is not known is refused, and not passed over. To
//! pass over it would be to change, without a word, who has access to the
//! space. The records in the space are not here: they are in repos, which move
//! by themselves. Nor are those who asked to be told of news.
//!
//! The format has no place for who was taken out of the writers. Without it the
//! space's next host would let them in again by what they had written before, so
//! it is said here in a field of the archive's metadata, [`TAKEN_OUT`], which
//! nobody else knows. Whoever does not know it passes it over: the reference's
//! PDS does, and so did this one before it had it.

use crate::star::{self, Item, LIMITS, Reader as Pairs, StarError, fields};
use crate::{MEMBER_COLLECTION, Member, Policy, PolicyError, member_rkey, rkey_member};
use alloc::format;
use alloc::string::String;
use alloc::vec::{IntoIter, Vec};
use core::fmt;
use solarpds_drisl::{Encoder, Value};
use solarpds_syntax::{Did, SpaceRef, Tid};

/// The `$type` of the metadata of such an archive.
pub const SPACE_ARCHIVE_TYPE: &str = "atproto-space-meta";
/// The version of the archives made and read here. There is no other.
pub const SPACE_ARCHIVE_VERSION: i64 = 1;

/// How long a policy or a member may be in an archive, in bytes. That is less
/// than the format has as its limit. Each is taken apart in memory, where it can
/// be dozens of times as large as it was if it is made to be, and nothing that
/// is written here comes near.
pub const MAX_KEPT: usize = 65_536;

/// The field of the metadata that has those who were taken out of the writers: a
/// list of maps with `did`, `repoRev` and `spaceRev`, and with `when` if that is not
/// the time of `spaceRev`. The name is one that no later version of the format will
/// come to use.
pub const TAKEN_OUT: &str = "to.atpota.takenOut";
/// How long all of the metadata may be that is written here, in bytes. The format
/// has 65,536 for its limit.
const MAX_META: usize = 49_152;

/// The key of the policy.
const POLICY: &str = "policy";
/// What the key of a writer starts with. A DID follows.
const WRITER: &str = "writer/";

/// One who writes in a space, as its authority knows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Writer<'a> {
    /// Who.
    pub did: Did<'a>,
    /// The revision of their repo that was last heard of.
    pub repo_rev: Tid,
    /// The digest their repo had then, as [`crate::SetHash::data`].
    pub data: [u8; 32],
    /// The space's revision that this news of them had.
    pub space_rev: Tid,
}

/// One who was taken out of a space's writers and has not been let in since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakenOut<'a> {
    /// Who.
    pub did: Did<'a>,
    /// The revision that their repo had been heard to be at. Only word of a later
    /// one is of something that they wrote after that.
    pub repo_rev: Tid,
    /// The space's revision with which those who follow the space hear that they were
    /// taken out. It can be from long after that, when it was said anew.
    pub space_rev: Tid,
    /// When they were taken out, in microseconds since 1970.
    pub when: u64,
}

/// Those taken out of a space's writers, as they go into an archive of it: as many
/// as there is room for.
#[derive(Debug, Default)]
pub struct AllTakenOut {
    /// Each of them, written out.
    bytes: Vec<u8>,
    /// How many they are.
    count: usize,
}

impl AllTakenOut {
    /// None so far.
    pub fn new() -> AllTakenOut {
        AllTakenOut::default()
    }

    /// Takes in one more, and says whether there was room. Whoever was taken out
    /// last goes first: it is those of long ago that are done without.
    pub fn add(&mut self, one: &TakenOut<'_>) -> bool {
        let mut bytes = Vec::with_capacity(112);
        let mut fields = Encoder::new(&mut bytes);
        // The revision has a time in it, and mostly it is this one.
        let when = Some(one.when).filter(|when| *when != one.space_rev.timestamp_micros());
        let when = when.and_then(|when| i64::try_from(when).ok());
        fields
            .map(3 + usize::from(when.is_some()))
            .text("did")
            .text(one.did.as_str());
        if let Some(when) = when {
            fields.text("when").int(when);
        }
        fields
            .text("repoRev")
            .text(&format!("{}", one.repo_rev))
            .text("spaceRev")
            .text(&format!("{}", one.space_rev));
        // What is in the metadata besides has far less than this to itself.
        let room = MAX_META - MAX_META / 8;
        let fits = self.bytes.len() + bytes.len() <= room;
        if fits {
            self.bytes.append(&mut bytes);
            self.count += 1;
        }
        fits
    }
}

/// Appends the start of an archive and the policy, and says nothing of who was taken
/// out of the writers, as the reference does not. Every [`member`] follows, then every
/// [`writer`], then [`end`].
pub fn head(space: SpaceRef<'_>, policy: &Policy, out: &mut Vec<u8>) {
    start(space, policy, None, out);
}

/// The same, with who was taken out of the writers. That nobody was is said too, or it
/// could not be told from an archive that says nothing of it.
pub fn head_with(space: SpaceRef<'_>, policy: &Policy, taken_out: &AllTakenOut, out: &mut Vec<u8>) {
    start(space, policy, Some(taken_out), out);
}

/// Appends the start of an archive and the policy.
fn start(space: SpaceRef<'_>, policy: &Policy, taken_out: Option<&AllTakenOut>, out: &mut Vec<u8>) {
    let mut meta = Vec::with_capacity(320 + taken_out.map_or(0, |all| all.bytes.len()));
    // DRISL has the shorter keys first, and those of one length by letter.
    let mut fields = Encoder::new(&mut meta);
    fields
        .map(3 + usize::from(taken_out.is_some()))
        .text("ver")
        .int(SPACE_ARCHIVE_VERSION)
        .text("$type")
        .text(SPACE_ARCHIVE_TYPE)
        .text("space")
        .text(space.as_str());
    if let Some(all) = taken_out {
        fields.text(TAKEN_OUT).array(all.count);
        meta.extend_from_slice(&all.bytes);
    }
    star::head(&meta, out);
    pair(POLICY, &policy.json(), out);
}

/// Appends a member. They go in the order of [`member_rkey`], and only under a
/// policy that has a list of them.
pub fn member(did: Did<'_>, member: Member, out: &mut Vec<u8>) {
    let key = format!("{MEMBER_COLLECTION}/{}", member_rkey(did));
    pair(&key, &member.record(), out);
}

/// Appends a writer. They go in the order of their DIDs.
pub fn writer(writer: &Writer<'_>, out: &mut Vec<u8>) {
    let mut value = Vec::with_capacity(96);
    Encoder::new(&mut value)
        .map(3)
        .text("data")
        .bytes(&writer.data)
        .text("repoRev")
        .text(&format!("{}", writer.repo_rev))
        .text("spaceRev")
        .text(&format!("{}", writer.space_rev));
    let key = format!("{WRITER}{}", writer.did);
    star::pair(key.as_bytes(), &value, out);
}

/// Appends the end.
pub fn end(out: &mut Vec<u8>) {
    star::end(out);
}

/// Appends a key and an object.
fn pair(key: &str, object: &Value, out: &mut Vec<u8>) {
    let mut value = Vec::new();
    // This fails for a damaged link alone, and there are none in these.
    object.encode(&mut value);
    star::pair(key.as_bytes(), &value, out);
}

/// Why an archive of a space's state is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaError {
    /// It is no archive that can be read.
    Star(StarError),
    /// Its metadata is not that of a space, or of a version that is not known.
    Metadata,
    /// A section is out of its place, or a key of one is, or is there twice.
    OutOfOrder,
    /// It has no policy.
    NoPolicy,
    /// Its policy is not known here, or is not valid.
    Policy(PolicyError),
    /// It has something that the policy does not keep, or a member that is not
    /// written as one.
    State,
    /// It has a writer that is not written as one.
    Writer,
}

impl fmt::Display for MetaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MetaError::Star(e) => return e.fmt(f),
            MetaError::Policy(e) => return e.fmt(f),
            MetaError::Metadata => "The archive is not of a space's state.",
            MetaError::OutOfOrder => {
                "The archive has the space's state out of order, or a part of it twice."
            }
            MetaError::NoPolicy => "The archive has no policy for the space.",
            MetaError::State => {
                "The archive has something in it that the space's policy does not keep, or a \
                 member that is not valid."
            }
            MetaError::Writer => "The archive has a writer in it that is not valid.",
        })
    }
}

impl core::error::Error for MetaError {}

/// Something read. Each borrows the reader until the next is asked for.
#[derive(Debug, PartialEq, Eq)]
pub enum Entry<'r> {
    /// The space it is of, which comes first, once.
    Space(SpaceRef<'r>),
    /// Its policy, which comes next, once.
    Policy(Policy),
    /// One who was taken out of its writers. Those come next.
    TakenOut {
        /// Who. This is a DID.
        did: String,
        /// See [`TakenOut::repo_rev`].
        repo_rev: Tid,
        /// See [`TakenOut::space_rev`].
        space_rev: Tid,
        /// See [`TakenOut::when`].
        when: u64,
    },
    /// A member, each once.
    Member {
        /// Who. This is a DID.
        did: String,
        /// What they may do.
        member: Member,
    },
    /// A writer, each once.
    Writer(Writer<'r>),
    /// The end, which comes last, once.
    End,
}

/// The sections, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    /// Before any of them.
    Head,
    /// The policy.
    Policy,
    /// What it keeps.
    State,
    /// The writers.
    Writers,
}

/// Reads an archive of a space's state from the bytes it is fed.
///
/// It is used as [`crate::star::Reader`] is, holds as little, and has the same
/// limits and [`MAX_KEPT`]. What it gives has been checked, but for two things that are not its
/// to judge: whose the space is, and whether a revision is in the future.
#[derive(Debug)]
pub struct Reader {
    /// The archive.
    pairs: Pairs,
    /// The section that the last pair was in.
    section: Section,
    /// The key of that pair.
    last: Vec<u8>,
    /// Whether the policy has a list of members.
    members: bool,
    /// Those the metadata says were taken out of the writers, who are given after
    /// the policy.
    taken_out: IntoIter<(String, Tid, Tid, u64)>,
    /// Whether it says who they are, if only that there are none.
    names_taken_out: bool,
    /// What was wrong, if something was.
    failed: Option<MetaError>,
}

impl Default for Reader {
    fn default() -> Reader {
        Reader::new()
    }
}

impl Reader {
    /// A reader at the start of an archive.
    pub fn new() -> Reader {
        Reader {
            pairs: Pairs::in_any_order(LIMITS),
            section: Section::Head,
            last: Vec::new(),
            members: false,
            taken_out: Vec::new().into_iter(),
            names_taken_out: false,
            failed: None,
        }
    }

    /// Takes the next bytes of the archive, however many there are.
    pub fn feed(&mut self, bytes: &[u8]) {
        if self.failed.is_none() {
            self.pairs.feed(bytes);
        }
    }

    /// What comes next, or `None` if more bytes are needed first. After an
    /// error it gives the same one each time.
    #[expect(
        clippy::should_implement_trait,
        reason = "what it gives borrows the reader, which an iterator's cannot"
    )]
    pub fn next(&mut self) -> Result<Option<Entry<'_>>, MetaError> {
        if let Some(e) = &self.failed {
            return Err(e.clone());
        }
        if self.section >= Section::Policy
            && let Some((did, repo_rev, space_rev, when)) = self.taken_out.next()
        {
            return Ok(Some(Entry::TakenOut {
                did,
                repo_rev,
                space_rev,
                when,
            }));
        }
        // Each part apart, since what is given borrows the pairs alone.
        let item = self.pairs.next().map_err(MetaError::Star);
        if let Ok(Some(Item::Meta(meta))) = &item {
            let named = taken_out(meta);
            self.names_taken_out = named.is_some();
            self.taken_out = named.unwrap_or_default().into_iter();
        }
        let place = (&mut self.section, &mut self.last, &mut self.members);
        let entry = match item {
            Ok(None) => return Ok(None),
            Ok(Some(item)) => entry(item, place),
            Err(e) => Err(e),
        };
        entry.map(Some).inspect_err(|e| {
            self.failed = Some(e.clone());
        })
    }

    /// Whether the archive says who was taken out of the writers, if only that nobody
    /// was. It is known once [`Entry::Space`] has been given.
    pub fn names_taken_out(&self) -> bool {
        self.names_taken_out
    }

    /// Says that the archive has no more bytes. It is an error unless
    /// [`Entry::End`] was given and nothing came after.
    pub fn finish(self) -> Result<(), MetaError> {
        match self.failed {
            Some(e) => Err(e),
            None => self.pairs.finish().map_err(MetaError::Star),
        }
    }
}

/// What a part of an archive says of a space, if it is in its place: after what
/// was in this section, under this key. That is then moved on.
fn entry<'r>(
    item: Item<'r>,
    (section, last, members): (&mut Section, &mut Vec<u8>, &mut bool),
) -> Result<Entry<'r>, MetaError> {
    let (key, value) = match item {
        Item::Meta(meta) => return space(meta).map(Entry::Space).ok_or(MetaError::Metadata),
        Item::End if *section < Section::Policy => return Err(MetaError::NoPolicy),
        Item::End => return Ok(Entry::End),
        Item::Pair { key, value } => (key, value),
    };
    // One that is not text is under no key that is known.
    let text = core::str::from_utf8(key).map_err(|_| MetaError::State)?;
    let writer = text.strip_prefix(WRITER);
    let this = match writer {
        _ if text == POLICY => Section::Policy,
        Some(_) => Section::Writers,
        None => Section::State,
    };
    if this < *section || (this == *section && key <= last.as_slice()) {
        return Err(MetaError::OutOfOrder);
    }
    if *section < Section::Policy && this != Section::Policy {
        return Err(MetaError::NoPolicy);
    }
    *section = this;
    last.clear();
    last.extend_from_slice(key);
    if this == Section::Policy {
        let invalid = |why: &str| MetaError::Policy(PolicyError::Invalid(why.into()));
        let policy = kept(value)?
            .ok_or_else(|| invalid("The policy in the archive is not canonical DRISL."))?;
        let policy = Policy::read(&policy).map_err(MetaError::Policy)?;
        *members = matches!(policy, Policy::Member { .. });
        return Ok(Entry::Policy(policy));
    }
    if let Some(did) = writer {
        return read_writer(did, value)
            .map(Entry::Writer)
            .ok_or(MetaError::Writer);
    }
    if !*members {
        return Err(MetaError::State);
    }
    let did = member_did(text).ok_or(MetaError::State)?;
    let member = kept(value)?.and_then(|record| Member::read(&record));
    Ok(Entry::Member {
        did,
        member: member.ok_or(MetaError::State)?,
    })
}

/// Takes apart what a policy keeps, or the policy itself. `None` if it is not
/// canonical DRISL.
fn kept(value: &[u8]) -> Result<Option<Value>, MetaError> {
    if value.len() > MAX_KEPT {
        return Err(MetaError::Star(StarError::TooLarge));
    }
    Ok(Value::decode(value).ok())
}

/// Those the metadata says were taken out of the writers. Whatever does not read as
/// it is written here is passed over: the space is as good without it as one from a
/// server that says nothing of them, which is `None`.
fn taken_out(meta: &[u8]) -> Option<Vec<(String, Tid, Tid, u64)>> {
    let mut named = None;
    // If the metadata is none at all, that is found where the space is read from it.
    let _ = fields(meta, |key, mut value| {
        let Some(count) = value.array_len().ok().filter(|_| key == TAKEN_OUT) else {
            return;
        };
        let all = named.get_or_insert_with(Vec::new);
        for _ in 0..count {
            let Ok(one) = value.skip() else {
                return;
            };
            all.extend(one_taken_out(one));
        }
    });
    named
}

/// One of them. Fields that are not known are let through and forgotten.
fn one_taken_out(value: &[u8]) -> Option<(String, Tid, Tid, u64)> {
    let (mut did, mut repo_rev, mut space_rev, mut when) = (None, None, None, None);
    let tid = |text: Result<&str, _>| text.ok().and_then(|text| Tid::parse(text).ok());
    fields(value, |key, mut value| match key {
        "did" => did = value.text().ok().and_then(|text| Did::new(text).ok()),
        "repoRev" => repo_rev = tid(value.text()),
        "spaceRev" => space_rev = tid(value.text()),
        "when" => when = value.int().ok().and_then(|at| u64::try_from(at).ok()),
        _ => {}
    })?;
    let when = when.or(space_rev.map(|rev| rev.timestamp_micros()));
    Some((did?.as_str().into(), repo_rev?, space_rev?, when?))
}

/// The space that metadata is of. Fields that are not known are let through and
/// forgotten.
fn space(meta: &[u8]) -> Option<SpaceRef<'_>> {
    let (mut kind, mut version, mut space) = (false, false, None);
    fields(meta, |key, mut value| match key {
        "$type" => kind = value.text() == Ok(SPACE_ARCHIVE_TYPE),
        "ver" => version = value.int() == Ok(SPACE_ARCHIVE_VERSION),
        "space" => space = value.text().ok().and_then(|text| SpaceRef::new(text).ok()),
        _ => {}
    })?;
    space.filter(|_| kind && version)
}

/// The DID of the member under this key. There is one key for each DID, so that
/// nobody can be there twice.
fn member_did(key: &str) -> Option<String> {
    let rkey = key.strip_prefix(MEMBER_COLLECTION)?.strip_prefix('/')?;
    let did = rkey_member(rkey);
    (member_rkey(Did::new(&did).ok()?) == rkey).then_some(did)
}

/// The writer with this DID. Fields that are not known are let through and
/// forgotten.
fn read_writer<'a>(did: &'a str, value: &'a [u8]) -> Option<Writer<'a>> {
    let (mut repo_rev, mut data, mut space_rev) = (None, None, None);
    fields(value, |key, mut value| match key {
        "repoRev" => repo_rev = value.text().ok().and_then(|text| Tid::parse(text).ok()),
        "data" => data = value.bytes().ok().and_then(|bytes| bytes.try_into().ok()),
        "spaceRev" => space_rev = value.text().ok().and_then(|text| Tid::parse(text).ok()),
        _ => {}
    })?;
    Some(Writer {
        did: Did::new(did).ok()?,
        repo_rev: repo_rev?,
        data: data?,
        space_rev: space_rev?,
    })
}
