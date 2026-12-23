//! What an account has in spaces, on its way in from the server it leaves: the
//! policy and the members of those that are its own, its repo in each, and the
//! blobs those name.
//!
//! All of it can be done again at any time, and is when a move is run again: a
//! repo that is here as the old server has it is left alone, and a blob that is
//! here is not asked for.

use super::into::take_blob;
use super::listed::{Head, Heard, Listed, each_space};
use super::remote::{Failed, Remote};
use super::unended;
use crate::now_micros;
use solarpds_drisl::Cid;
use solarpds_store::space::SpaceError;
use solarpds_store::{Account, Store};
use solarpds_syntax::SpaceRef;
use std::collections::BTreeSet;
use std::fmt;
use std::io::{Read, Seek};

/// The most taken of a space's policy, members and writers, in bytes: as much as
/// a server takes of them from an app.
const MAX_META: u64 = 4 * 1024 * 1024;

/// How many of the spaces that failed are named at the end. Each has been named
/// with what was wrong by then.
const NAMED: usize = 3;

/// What an account has in spaces, being copied here.
pub(super) struct Arriving<'a> {
    /// The server it leaves, with its session there.
    pub(super) old: &'a Remote,
    /// The store it comes to.
    pub(super) store: &'a mut Store,
    /// The account, as it is here.
    pub(super) account: &'a Account,
}

/// What came of copying.
#[derive(Debug, Default)]
pub(super) struct Copied {
    /// How many spaces the old server has for the account; `None` if it is from
    /// before there were any.
    pub(super) spaces: Option<usize>,
    /// How many of them could not be copied.
    pub(super) failed: usize,
    /// The first of those.
    pub(super) named: Vec<String>,
}

impl fmt::Display for Copied {
    /// Which could not be copied.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.named.join(", "))?;
        match self.failed.saturating_sub(self.named.len()) {
            0 => Ok(()),
            more => write!(f, " and {more} more"),
        }
    }
}

/// Why something was not copied.
enum Trouble {
    /// There is no going on: the old server cannot be reached, or the store does
    /// not take anything.
    All(String),
    /// Something is wrong with this space alone.
    This(String),
}

impl From<Failed> for Trouble {
    fn from(failed: Failed) -> Trouble {
        match failed.status {
            Some(_) => Trouble::This(failed.words),
            None => Trouble::All(failed.words),
        }
    }
}

/// A fault of what there is of a space here, or of the store itself.
impl From<String> for Trouble {
    fn from(why: String) -> Trouble {
        Trouble::All(why)
    }
}

impl From<Trouble> for String {
    fn from(trouble: Trouble) -> String {
        match trouble {
            Trouble::All(why) | Trouble::This(why) => why,
        }
    }
}

/// How the repo in a space that is here stands to the one at the old server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// It is a copy of it, or there is nothing there to copy.
    Same,
    /// It is not one, or is one of what that was before.
    Behind,
    /// It is newer than what is there, and no copy of it: the account wrote it
    /// here, before it left without its spaces.
    Newer,
}

impl Arriving<'_> {
    /// Copies all of it, saying what it does. A space of which something fails
    /// is named, and the others are copied all the same; what stops everything
    /// is an error.
    ///
    /// `moved` is whether the account's identity names this server already. Then
    /// what the old server no longer lists is left here as it is: it is not the
    /// old server that says what the account has.
    pub(super) fn copy(&mut self, moved: bool) -> Result<Copied, String> {
        let (old, did) = (self.old, self.account.did.as_str());
        let mut copied = Copied::default();
        let mut gone = self.own()?;
        let heard = each_space(old, did, &mut |listed| {
            gone.remove(&listed.space);
            match self.bring(listed) {
                Ok(true) => println!("copied what {did} has in {}", listed.space),
                Ok(false) => {}
                Err(Trouble::All(why)) => return Err(format!("{}: {why}", listed.space)),
                Err(Trouble::This(why)) => {
                    println!("{} was not copied: {why}", listed.space);
                    copied.failed += 1;
                    if copied.named.len() < NAMED {
                        copied.named.push(listed.space.clone());
                    }
                }
            }
            Ok(())
        })?;
        let Heard::All(spaces) = heard else {
            return Ok(copied);
        };
        copied.spaces = Some(spaces);
        if !moved {
            for space in &gone {
                self.gone(space)?;
            }
        }
        Ok(copied)
    }

    /// Whether what the old server has is still what was copied here; if not,
    /// the error says what is not, and what to do. The policy, the members and
    /// the writers of the account's own spaces are copied once more meanwhile:
    /// others write in them all the time, which is no reason to begin again.
    pub(super) fn check(&mut self) -> Result<(), String> {
        let (old, did) = (self.old, self.account.did.as_str());
        let again = "run move-in again without --token to copy it again";
        let mut gone = self.own()?;
        let heard = each_space(old, did, &mut |listed| {
            gone.remove(&listed.space);
            let space = listed.space()?;
            let without = |why: String| {
                format!(
                    "{space}: {}. Run move-in again to try again, or give --without-spaces to \
                     move without any of {did}'s spaces",
                    unended(&why)
                )
            };
            let copied = format!(
                "what {did} has in {space} at {} has not been copied here: {again}",
                old.base
            );
            if listed.is_of(did) {
                if !self.here(space)? {
                    return Err(copied);
                }
                self.bring_meta(space).map_err(|e| without(e.into()))?;
            }
            match self.standing(space, listed.head.clone().map_err(without)?)? {
                Standing::Same | Standing::Newer => Ok(()),
                Standing::Behind if self.is_empty(space)? => Err(copied),
                Standing::Behind => Err(format!(
                    "{did} has been written to in {space} at {} since it was copied here; the \
                     copy here would lose that: {again}",
                    old.base
                )),
            }
        })?;
        if heard == Heard::NoSuchMethod {
            return match self.brought()? {
                Some(space) => Err(format!(
                    "{} says that it has no spaces, and {space} was copied from there: run \
                     move-in again once it answers as it did, or give --without-spaces to move \
                     with what is here",
                    old.base
                )),
                None => Ok(()),
            };
        }
        for space in &gone {
            if self.is_brought(SpaceRef::new(space).map_err(|e| e.to_string())?)? {
                return Err(format!(
                    "{space} has been deleted at {} since it was copied here: run move-in again \
                     without --token to delete it here too",
                    old.base
                ));
            }
        }
        Ok(())
    }

    /// Copies the blobs the repos here name that are not here yet; returns how
    /// many. As for those of the public repo, one that the old server will not
    /// give is said and passed over.
    pub(super) fn copy_blobs(&self) -> Result<usize, String> {
        let did = self.account.did.as_str();
        let (mut copied, mut failed) = (0, None);
        self.store
            .space_missing_blobs(self.account, &mut |wanted, space| {
                if failed.is_some() {
                    return;
                }
                let cid = wanted.to_string();
                let query = [("space", space), ("repo", did), ("cid", &cid)];
                match take_blob(
                    self.old,
                    self.store,
                    self.account,
                    ("com.atproto.space.getBlob", &query),
                    wanted,
                ) {
                    Ok(taken) => copied += usize::from(taken),
                    Err(e) => failed = Some(e),
                }
            })
            .map_err(|e| e.to_string())?;
        failed.map_or(Ok(copied), Err)
    }

    /// How many blobs the repos here name that are not here, and the first of
    /// them with a space it is named in.
    pub(super) fn missing(&self) -> Result<(usize, Option<(Cid, String)>), String> {
        let (mut missing, mut first) = (0, None);
        self.store
            .space_missing_blobs(self.account, &mut |cid, space| {
                missing += 1;
                first.get_or_insert_with(|| (*cid, space.to_owned()));
            })
            .map_err(|e| e.to_string())?;
        Ok((missing, first))
    }

    /// Copies what the account has in one space, if it is not here as it is
    /// there; says whether there was anything to copy.
    fn bring(&mut self, listed: &Listed) -> Result<bool, Trouble> {
        let space = listed.space()?;
        let mut new = false;
        // The space first, which the authority's own repo in it needs here: some
        // of what is in that is written from the policy and the members.
        if listed.is_of(&self.account.did) {
            new = !self.here(space)?;
            self.bring_meta(space)?;
        }
        let there = listed.head.clone().map_err(Trouble::This)?;
        match self.standing(space, there)? {
            Standing::Same => Ok(new),
            Standing::Newer => {
                println!(
                    "what {} has in {space} is newer here than at {}, and is left as it is",
                    self.account.did, self.old.base
                );
                Ok(new)
            }
            Standing::Behind => {
                self.bring_repo(space)?;
                Ok(true)
            }
        }
    }

    /// Copies the policy, the members and the writers of a space that is the
    /// account's own.
    fn bring_meta(&self, space: SpaceRef<'_>) -> Result<(), Trouble> {
        let mut answer = self.old.open(
            "com.atproto.space.exportSpaceMeta",
            &[("space", space.as_str())],
        )?;
        // To a file first, since the store is locked for as long as it is read.
        let mut file = self.store.scratch().map_err(|e| e.to_string())?;
        let copied = std::io::copy(&mut (&mut answer.body).take(MAX_META + 1), &mut file);
        let length = match (copied, answer.body.failure()) {
            (_, Some(failure)) => {
                return Err(Trouble::This(format!(
                    "its policy and members did not come whole: {failure}"
                )));
            }
            (copied, None) => copied.map_err(|e| e.to_string())?,
        };
        if length > MAX_META {
            return Err(Trouble::This(
                "its policy and members are more than 4 MiB".into(),
            ));
        }
        file.rewind().map_err(|e| e.to_string())?;
        self.store
            .space_meta_import(self.account, space, &mut file, now_micros()?)
            .map_err(|e| trouble(&e))?;
        Ok(())
    }

    /// Copies the account's repo in a space, in the place of what is here of it.
    fn bring_repo(&mut self, space: SpaceRef<'_>) -> Result<(), Trouble> {
        let query = [
            ("space", space.as_str()),
            ("repo", self.account.did.as_str()),
        ];
        let mut answer = self.old.open("com.atproto.space.getRepo", &query)?;
        let taken =
            self.store
                .space_import_repo(self.account, space, &mut answer.body, now_micros()?);
        match (taken, answer.body.failure()) {
            (Ok(_), _) => Ok(()),
            (Err(_), Some(failure)) => Err(Trouble::This(format!(
                "the repo did not come whole: {failure}"
            ))),
            (Err(e), None) => Err(trouble(&e)),
        }
    }

    /// Deletes a space of the account's own here that the old server does not
    /// have any more, if this move had brought it. One that was here before is
    /// left: the account did not take it along when it went.
    fn gone(&self, space: &str) -> Result<(), String> {
        let named = SpaceRef::new(space).map_err(|e| e.to_string())?;
        if !self.is_brought(named)? {
            println!(
                "{space} is here, and not at {}: it is left as it is, and is {}'s again once the \
                 move is done",
                self.old.base, self.account.did
            );
            return Ok(());
        }
        if let Some(hosted) = self.store.hosted_space(named).map_err(|e| e.to_string())? {
            self.store
                .space_deleted_meanwhile(&hosted, now_micros()?)
                .map_err(|e| e.to_string())?;
            println!(
                "{space} has been deleted at {} since it was copied here, and is deleted here too",
                self.old.base
            );
        }
        Ok(())
    }

    /// The spaces the account is the authority of that are here and not deleted.
    /// The store has a bound for how many there can be.
    fn own(&self) -> Result<BTreeSet<String>, String> {
        let mut own = BTreeSet::new();
        let did = self.account.did.as_str();
        let authority = solarpds_syntax::Did::new(did).map_err(|e| e.to_string())?;
        self.store
            .spaces_of(self.account, Some(authority), None, None, &mut |space| {
                own.insert(space.to_owned());
                true
            })
            .map_err(|e| e.to_string())?;
        Ok(own)
    }

    /// Whether a space of the account's own is here, and not deleted.
    fn here(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
        Ok(hosted.is_some_and(|hosted| hosted.policy().is_some()))
    }

    /// Where the account's repo in a space stands here, if there is one.
    fn head(&self, space: SpaceRef<'_>) -> Result<Option<Head>, String> {
        let head = self
            .store
            .space_head(self.account, space)
            .map_err(|e| e.to_string())?;
        Ok(head.map(|head| (head.rev, head.data)))
    }

    /// Whether nothing of the account's repo in a space has been copied: there
    /// is none, or only what is written in it from the policy and the members.
    fn is_empty(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        let from = self.source(space)?.or(self.head(space)?);
        Ok(from.is_none_or(|(rev, _)| rev.as_u64() == 0))
    }

    /// Where the repo here stood when it was copied, if this move did that.
    fn source(&self, space: SpaceRef<'_>) -> Result<Option<Head>, String> {
        let head = self
            .store
            .space_head(self.account, space)
            .map_err(|e| e.to_string())?;
        match head {
            Some(head) => self.store.space_source(&head).map_err(|e| e.to_string()),
            None => Ok(None),
        }
    }

    /// Whether this move has brought something of a space.
    fn is_brought(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        Ok(self.source(space)?.is_some())
    }

    /// A space this move has brought something of, if it has of any.
    fn brought(&self) -> Result<Option<String>, String> {
        let mut after: Option<String> = None;
        loop {
            let mut next = None;
            self.store
                .spaces_of(self.account, None, None, after.as_deref(), &mut |space| {
                    next = Some(space.to_owned());
                    false
                })
                .map_err(|e| e.to_string())?;
            let Some(space) = next else {
                return Ok(None);
            };
            if self.is_brought(SpaceRef::new(&space).map_err(|e| e.to_string())?)? {
                return Ok(Some(space));
            }
            after = Some(space);
        }
    }

    /// How the repo here stands to where the old server's stands. One that is
    /// taken in is given a later revision here than it had there, so it goes by
    /// what it was copied from.
    fn standing(&self, space: SpaceRef<'_>, there: Option<Head>) -> Result<Standing, String> {
        let Some(there) = there else {
            return Ok(Standing::Same);
        };
        let Some(here) = self.source(space)?.or(self.head(space)?) else {
            return Ok(Standing::Behind);
        };
        Ok(if here == there {
            Standing::Same
        } else if here.0 > there.0 {
            Standing::Newer
        } else {
            Standing::Behind
        })
    }
}

/// Whether what the store said is of the archive it was given, or of the store.
fn trouble(e: &SpaceError) -> Trouble {
    match e {
        SpaceError::Store(e) => Trouble::All(e.to_string()),
        other => Trouble::This(other.to_string()),
    }
}
