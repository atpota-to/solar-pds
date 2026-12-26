//! The spaces another server says an account has, and where the account's repo
//! in each of them stands there. Both ways of moving go by it: moving in for
//! what there is to copy, and moving out for what the new server took.

use super::remote::{Failed, Remote, text_of};
use super::same::Side;
use super::space_of;
use solarpds_drisl::Value;
use solarpds_server::identity::unended;
use solarpds_store::Store;
use solarpds_store::space::{Settings, SpaceError, archive_settings, nothing_written};
use solarpds_syntax::{SpaceRef, Tid};
use std::collections::HashSet;
use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::io::{Read, Seek};

/// Where a repo stands: its revision, and the digest of its records.
pub(super) type Head = (Tid, [u8; 32]);

/// How many spaces a page of the list is asked for, which is the most there can
/// be on one.
const PAGE: &str = "100";

/// The most spaces a list may name. It is far more than anybody is in, and
/// there so that a list that never ends does.
const MOST: usize = 200_000;

/// How many pages in a row may name nothing new. A server that leaves something
/// out of a page may send an empty one, and has more after it.
const EMPTY_PAGES: usize = 20;

/// The most taken of a space's policy, members and writers, in bytes: as much as
/// a server takes of them from an app.
const MAX_META: u64 = 4 * 1024 * 1024;

/// How long a cursor may be, in bytes.
const CURSOR: usize = 1024;

/// A space on the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Listed {
    /// The space.
    pub(super) space: String,
    /// Where the account's repo in it stands; `None` if it has none there. Or
    /// why the server did not say, which is a fault of this one alone.
    pub(super) head: Result<Option<Head>, String>,
}

impl Listed {
    /// Its reference, which was looked at when the list was read.
    pub(super) fn space(&self) -> Result<SpaceRef<'_>, String> {
        space_of(&self.space)
    }
}

/// What a server said when it was asked which spaces an account has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Heard {
    /// It does not know the question: it is from before there were spaces, and
    /// has none.
    NoSuchMethod,
    /// All of them, and that is how many.
    All(usize),
}

/// Asks a server for every space the account has, and gives each to `each` as
/// the page it is on has come, once.
///
/// The list is not held, only a hash of each name, so as to see that it gets
/// on: a server, hostile or broken, can neither keep it going for ever nor
/// make it hold much.
///
/// Of the spaces in `left` nothing is asked besides, whatever the list says of
/// them or does not.
pub(super) fn each_space(
    server: &Remote,
    did: &str,
    left: &[String],
    each: &mut dyn FnMut(&Listed) -> Result<(), String>,
) -> Result<Heard, String> {
    let refused = |why: &str| format!("{}'s list of {did}'s spaces {why}", server.base);
    let (keys, mut named) = (RandomState::new(), HashSet::new());
    let mut cursor: Option<String> = None;
    let mut idle = 0;
    loop {
        let mut query = vec![("limit", PAGE)];
        query.extend(cursor.as_deref().map(|cursor| ("cursor", cursor)));
        let page = match server.get("com.atproto.space.listSpaces", &query) {
            Err(e) if cursor.is_none() && e.no_such_method() => return Ok(Heard::NoSuchMethod),
            // So an app password is answered, and the pass of a door that leads out of here.
            Err(e) if cursor.is_none() && (e.is("InvalidToken") || e.is("Forbidden")) => {
                return Err(format!(
                    "{}. What {did} has in spaces is shown to its main password alone. From another \
                     Solar PDS it comes with `solarpds move-out`, run at that machine. \
                     --without-spaces leaves it there",
                    unended(&e.words)
                ));
            }
            page => page?,
        };
        // An answer of another form is no answer, and not that there are none.
        let Some(Value::Array(items)) = page.get("spaces") else {
            return Err(refused("is no list"));
        };
        let before = named.len();
        for item in items {
            let listed = listed(server, did, left, item)?;
            if !named.insert(keys.hash_one(&listed.space)) {
                continue;
            }
            if named.len() > MOST {
                return Err(refused(&format!("names more than {MOST}")));
            }
            each(&listed)?;
        }
        cursor = text_of(&page, "cursor").map(str::to_owned);
        match &cursor {
            None => return Ok(Heard::All(named.len())),
            Some(cursor) if cursor.len() > CURSOR => {
                return Err(refused("goes on by a cursor longer than 1 KiB"));
            }
            Some(_) => {}
        }
        idle = if named.len() == before { idle + 1 } else { 0 };
        if idle > EMPTY_PAGES {
            return Err(refused("goes on without naming another"));
        }
    }
}

/// One space as the list has it.
fn listed(server: &Remote, did: &str, left: &[String], item: &Value) -> Result<Listed, String> {
    let space = text_of(item, "space").unwrap_or_default();
    if SpaceRef::new(space).is_err() {
        return Err(format!(
            "{}'s list of {did}'s spaces has one that is not the name of a space: {:?}",
            server.base,
            space.chars().take(200).collect::<String>()
        ));
    }
    let space = space.to_owned();
    let head = match (item.get("repoRev"), item.get("data")) {
        (Some(rev), Some(data)) => head(rev, data).map(Some).ok_or_else(|| {
            format!(
                "{}'s list gives a revision or a digest for it that is not one",
                server.base
            )
        }),
        _ if left.contains(&space) => Ok(None),
        // Neither has to be on the list. What there is of the repo is asked for
        // before it is taken that there is none.
        _ => match head_there(server, &space, did) {
            Err(e) if e.status.is_some() => Err(e.words),
            asked => Ok(asked?),
        },
    };
    Ok(Listed { space, head })
}

/// Where the account's repo in a space stands at a server; `None` if it has none
/// there.
pub(super) fn head_there(server: &Remote, space: &str, did: &str) -> Result<Option<Head>, Failed> {
    let query = [("space", space), ("repo", did)];
    let latest = match server.get("com.atproto.space.getLatestCommit", &query) {
        Err(e) if e.is("RepoNotFound") || e.is("SpaceNotFound") => return Ok(None),
        latest => latest?,
    };
    let found = latest
        .get("commit")
        .and_then(|commit| head(commit.get("rev")?, commit.get("data")?));
    match found {
        Some(found) => Ok(Some(found)),
        None => Err(Failed::odd(format!(
            "{} does not say where {did}'s repo in {space} stands",
            server.base
        ))),
    }
}

/// What a server has of a space, with the archive that its settings came in if the
/// space is the account's `own`. `head` is where the account's repo in it stands
/// there, if the list has said that.
///
/// Of one of its own that is not there the repo is asked for all the same: a list,
/// if it names such a space, may be of before. What was written in it is gone with
/// a space that is deleted, and stays where an account has only moved on.
pub(super) fn side_there(
    server: &Remote,
    space: SpaceRef<'_>,
    did: &str,
    store: &Store,
    head: Option<Option<Head>>,
) -> Result<(Side, Option<File>), Failed> {
    let (settings, file) = if space.authority().as_str() == did {
        settings_there(server, space, store)?
    } else {
        (Settings::Not, None)
    };
    let gone = settings == Settings::Deleted;
    let head = match head.filter(|_| !gone) {
        Some(head) => head,
        None => head_there(server, space.as_str(), did)?
            .filter(|(_, data)| !gone || *data != nothing_written()),
    };
    Ok((Side::there(settings, head), file))
}

/// What a server has of a space besides the repos in it, where the account is the
/// space's authority: the settings, and the archive they came in, with the
/// writers. Without one it is gone there, which only a server that says so by
/// name is believed.
///
/// It is written to a file of `store`'s first, since that is locked for as long
/// as it takes an archive in.
pub(super) fn settings_there(
    server: &Remote,
    space: SpaceRef<'_>,
    store: &Store,
) -> Result<(Settings, Option<File>), Failed> {
    let here = Failed::unanswered;
    let there = Failed::odd;
    let query = [("space", space.as_str())];
    let mut answer = match server.open("com.atproto.space.exportSpaceMeta", &query) {
        Err(e) if e.is("SpaceNotFound") || e.is("SpaceDeleted") => {
            return Ok((Settings::Deleted, None));
        }
        answer => answer?,
    };
    let mut file = store.scratch().map_err(|e| here(e.to_string()))?;
    let copied = std::io::copy(&mut (&mut answer.body).take(MAX_META + 1), &mut file);
    if let Some(failure) = answer.body.failure() {
        return Err(there(format!(
            "its policy and members did not come whole: {failure}"
        )));
    }
    if copied.map_err(|e| here(e.to_string()))? > MAX_META {
        return Err(there("its policy and members are more than 4 MiB".into()));
    }
    let digest = file
        .rewind()
        .map_err(|e| SpaceError::Store(solarpds_store::Error::Io(e)))
        .and_then(|()| archive_settings(&mut file))
        .map_err(|e| match e {
            SpaceError::Store(e) => here(e.to_string()),
            e => there(e.to_string()),
        })?;
    file.rewind().map_err(|e| here(e.to_string()))?;
    Ok((Settings::Live(digest), Some(file)))
}

/// A revision and a digest as answers give them.
fn head(rev: &Value, data: &Value) -> Option<Head> {
    let (Value::Text(rev), Value::Bytes(data)) = (rev, data) else {
        return None;
    };
    Some((Tid::parse(rev).ok()?, data.as_slice().try_into().ok()?))
}
