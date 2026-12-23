//! What an account has in spaces, on its way in from the server it leaves: the
//! policy and the members of those that are its own, its repo in each, and the
//! blobs those name.
//!
//! All of it can be done again at any time, and is when a move is run again: a
//! repo that is here as the old server has it is left alone, and a blob that is
//! here is not asked for.
//!
//! An account that was here before may have left something here, and written or
//! deleted something else since. What went along with it when it left is what
//! the old server had then, so what that has now takes its place, also where it
//! is nothing. What did not go along was said to stay here. Both cannot be had,
//! so where there is something else at the old server its owner is asked which:
//! see [`Way`].

use super::into::take_blob;
use super::listed::{Head, Heard, Listed, each_space, head_there};
use super::remote::{Failed, Remote};
use super::{NAMED, a_few, is_named, kept_pds, names, same_address, typed, unended};
use crate::now_micros;
use solarpds_drisl::Cid;
use solarpds_repo::plc::State;
use solarpds_space::SetHash;
use solarpds_store::space::{ArchiveError, SpaceError, SpaceHead};
use solarpds_store::{Account, Store};
use solarpds_syntax::SpaceRef;
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::fmt;
use std::io::{Read, Seek};

/// The most taken of a space's policy, members and writers, in bytes: as much as
/// a server takes of them from an app.
const MAX_META: u64 = 4 * 1024 * 1024;

/// What an account has in spaces, being copied here.
pub(super) struct Arriving<'a> {
    /// The server it leaves, with its session there.
    pub(super) old: &'a Remote,
    /// The store it comes to.
    pub(super) store: &'a mut Store,
    /// The path of that store.
    pub(super) path: &'a str,
    /// The account, as it is here.
    pub(super) account: &'a Account,
    /// What the account's DID is now.
    pub(super) state: &'a State,
    /// The spaces in which what the old server has is to take the place of what
    /// is here, whatever that is.
    pub(super) replace: &'a [String],
    /// The spaces that are to stay as they are, at both.
    pub(super) leave: &'a [String],
    /// Whether the account comes straight home, once that has been asked: see
    /// [`Arriving::straight`].
    pub(super) straight: OnceCell<bool>,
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
        f.write_str(&a_few(&self.named, self.failed))
    }
}

impl Copied {
    /// Says what came of one space, and counts it if it failed. What stops
    /// everything is an error.
    fn count(
        &mut self,
        did: &str,
        space: &str,
        brought: Result<bool, Trouble>,
    ) -> Result<(), String> {
        match brought {
            Ok(true) => println!("copied what {did} has in {space}"),
            Ok(false) => {}
            Err(Trouble::All(why)) => return Err(format!("{space}: {why}")),
            Err(Trouble::This(why)) => {
                println!("{space} was not copied: {why}");
                self.failed += 1;
                if self.named.len() < NAMED {
                    self.named.push(space.to_owned());
                }
            }
        }
        Ok(())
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

/// What is to be done with what is here of a space, by what the old server has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// It was asked for that nothing is done with it.
    Leave,
    /// It is a copy of what is there, or neither has anything.
    Same,
    /// It is newer than what is there, and no copy of it: the account wrote it
    /// here, before it left without its spaces.
    Newer,
    /// What is there is to take its place.
    Bring,
    /// It is from there, or went there when the account left, and there is
    /// nothing there any more: it is to go.
    Clear,
    /// It is not from there and did not go there, and there is something else.
    Both,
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
        let (old, did, left) = (self.old, self.account.did.as_str(), self.leave);
        let mut copied = Copied::default();
        let mut unlisted = self.here_or_named()?;
        let heard = each_space(old, did, left, &mut |listed| {
            unlisted.remove(&listed.space);
            copied.count(did, &listed.space, self.bring(listed, moved))
        })?;
        if moved {
            return Ok(copied);
        }
        for space in self.replace.iter().chain(left) {
            if unlisted.contains(space) && !self.was_here(space)? {
                return Err(format!(
                    "nothing is known of {space}, which was named to this command: {} has no such \
                     space of {did}'s, and there is none here. No code has been asked for",
                    old.base
                ));
            }
        }
        let Heard::All(spaces) = heard else {
            return Ok(copied);
        };
        copied.spaces = Some(spaces);
        for space in &unlisted {
            copied.count(did, space, self.unlisted(space))?;
        }
        Ok(copied)
    }

    /// Whether what the old server has is still what was copied here; if not,
    /// the error says what is not, and what to do. The policy, the members and
    /// the writers of the account's own spaces are copied once more meanwhile:
    /// others write in them all the time, which is no reason to begin again.
    pub(super) fn check(&mut self) -> Result<(), String> {
        let (old, did, left) = (self.old, self.account.did.as_str(), self.leave);
        let again = "run move-in again without --token to copy it again";
        let mut unlisted = self.here_or_named()?;
        let without = |space: &str, why: String| {
            format!(
                "{space}: {}. Run move-in again to try again, give --leave-space {} to leave that \
                 one there, or --without-spaces to move without any of {did}'s spaces",
                unended(&why),
                typed(space)
            )
        };
        let heard = each_space(old, did, left, &mut |listed| {
            unlisted.remove(&listed.space);
            let space = listed.space()?;
            let without = |why| without(space.as_str(), why);
            let copied = format!(
                "what {did} has in {space} at {} has not been copied here: {again}",
                old.base
            );
            let there = listed.head.clone().map_err(without)?;
            let way = self.way(space, there, false)?;
            match way {
                Way::Leave => {
                    println!("{}", self.is_left(space, true));
                    return Ok(());
                }
                Way::Both => {
                    return Err(format!(
                        "{space}: {}. Run move-in again without --token",
                        self.both(space, there)
                    ));
                }
                _ => {}
            }
            if listed.is_of(did) {
                if !self.is_brought(space)? {
                    return Err(copied);
                }
                self.bring_meta(space).map_err(|e| without(e.into()))?;
            }
            match way {
                Way::Bring if self.is_empty(space)? => Err(copied),
                Way::Bring => Err(format!(
                    "{did} has been written to in {space} at {} since it was copied here; the \
                     copy here would lose that: {again}",
                    old.base
                )),
                Way::Clear => Err(self.is_gone(space)),
                Way::Leave | Way::Same | Way::Newer | Way::Both => Ok(()),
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
        for space in &unlisted {
            let named = SpaceRef::new(space).map_err(|e| e.to_string())?;
            if left.contains(space) {
                println!("{}", self.is_left(named, false));
            } else if self.here(named)? {
                if self.is_brought(named)? {
                    return Err(format!(
                        "{space} has been deleted at {} since it was copied here: run move-in \
                         again without --token to delete it here too",
                        old.base
                    ));
                }
            } else {
                let way = self.left_out(named).map_err(|e| without(space, e.into()))?;
                match way {
                    Way::Clear => return Err(self.is_gone(named)),
                    Way::Both => {
                        return Err(format!(
                            "{space}: {}. Run move-in again without --token",
                            self.both(named, None)
                        ));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Copies the blobs the repos here name that are not here yet; returns how
    /// many. As for those of the public repo, one that the old server will not
    /// give is said and passed over.
    pub(super) fn copy_blobs(&self) -> Result<usize, String> {
        let did = self.account.did.as_str();
        let mut copied = 0;
        self.each_missing(&mut |wanted, space| {
            let cid = wanted.to_string();
            let query = [("space", space), ("repo", did), ("cid", &cid)];
            let asked = ("com.atproto.space.getBlob", &query[..]);
            let taken = take_blob(self.old, self.store, self.account, asked, wanted)?;
            copied += usize::from(taken);
            Ok(())
        })?;
        Ok(copied)
    }

    /// How many blobs the repos here name that are not here, and the first of
    /// them with a space it is named in.
    pub(super) fn missing(&self) -> Result<(usize, Option<(Cid, String)>), String> {
        let (mut missing, mut first) = (0, None);
        self.each_missing(&mut |cid, space| {
            missing += 1;
            first.get_or_insert_with(|| (*cid, space.to_owned()));
            Ok(())
        })?;
        Ok((missing, first))
    }

    /// Gives every blob that is not here and that a record in a space names, with
    /// the space, until one fails. Not what is named only where nothing is to be
    /// asked for.
    fn each_missing(
        &self,
        each: &mut dyn FnMut(&Cid, &str) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut failed = None;
        self.store
            .space_missing_blobs(self.account, &mut |cid, space| {
                if failed.is_some() {
                    return;
                }
                let done = if self.leave.iter().any(|left| left == space) {
                    self.named_elsewhere(cid)
                        .and_then(|space| space.map_or(Ok(()), |space| each(cid, &space)))
                } else {
                    each(cid, space)
                };
                failed = done.err();
            })
            .map_err(|e| e.to_string())?;
        failed.map_or(Ok(()), Err)
    }

    /// A space, but for those that are left, in which the account names a blob.
    fn named_elsewhere(&self, cid: &Cid) -> Result<Option<String>, String> {
        let mut all = Vec::new();
        self.store
            .spaces_of(self.account, None, None, None, &mut |space| {
                all.push(space.to_owned());
                true
            })
            .map_err(|e| e.to_string())?;
        for space in all {
            if self.leave.contains(&space) {
                continue;
            }
            let named = SpaceRef::new(&space).map_err(|e| e.to_string())?;
            if let Some(head) = self.head(named)?
                && self
                    .store
                    .space_names(&head, cid)
                    .map_err(|e| e.to_string())?
            {
                return Ok(Some(space));
            }
        }
        Ok(None)
    }

    /// Copies what the account has in one space, if it is not here as it is
    /// there; says whether there was anything to copy. What is to be done is
    /// known before anything of the space is changed.
    fn bring(&mut self, listed: &Listed, moved: bool) -> Result<bool, Trouble> {
        let space = listed.space()?;
        if self.is_to_stay(space) {
            println!("{}", self.is_left(space, true));
            return Ok(false);
        }
        let own = listed.is_of(&self.account.did);
        let there = listed.head.clone().map_err(Trouble::This)?;
        let way = self.way(space, there, moved)?;
        if way == Way::Both {
            return Err(Trouble::This(if moved {
                format!(
                    "what is here did not come from {}, and is left",
                    self.old.base
                )
            } else {
                self.both(space, there)
            }));
        }
        let mut new = false;
        // The space first, which the authority's own repo in it needs here: some
        // of what is in that is written from the policy and the members.
        if own {
            new = !self.here(space)?;
            self.bring_meta(space)?;
        }
        match way {
            Way::Leave | Way::Both | Way::Same => Ok(new),
            Way::Newer => {
                println!(
                    "what {} has in {space} is newer here than at {}, and is left as it is",
                    self.account.did, self.old.base
                );
                Ok(new)
            }
            // An archive of nothing deletes what is here as well.
            Way::Bring => {
                let written = self.is_written(space)?;
                self.bring_repo(space)?;
                if written && there.is_some_and(|there| has_nothing(&there)) {
                    self.say_cleared(space);
                    return Ok(new);
                }
                Ok(true)
            }
            // It is not the old server that says what the account has.
            Way::Clear if moved => Ok(new),
            Way::Clear => {
                self.clear(space)?;
                Ok(new)
            }
        }
    }

    /// Sees to a space that is here, or was named, and that the old server does
    /// not list; says whether something was copied.
    fn unlisted(&mut self, space: &str) -> Result<bool, Trouble> {
        let named = SpaceRef::new(space).map_err(|e| e.to_string())?;
        if self.is_to_stay(named) {
            println!("{}", self.is_left(named, false));
            return Ok(false);
        }
        let (live, replace) = (self.here(named)?, self.is_to_go(named));
        if live && !replace && !self.is_brought(named)? {
            println!(
                "{space} is here, and not at {}: it is left as it is, and is {}'s again once the \
                 move is done",
                self.old.base, self.account.did
            );
            return Ok(false);
        }
        if replace {
            let there = head_there(self.old, space, &self.account.did)?;
            if there.is_some_and(|there| !has_nothing(&there)) {
                let listed = Listed {
                    space: space.to_owned(),
                    head: Ok(there),
                };
                return self.bring(&listed, false);
            }
        }
        let way = self.left_out(named)?;
        if live {
            self.gone(named)?;
            return Ok(false);
        }
        match way {
            Way::Clear => self.clear(named)?,
            Way::Both => return Err(Trouble::This(self.both(named, None))),
            // There is nothing in it, and it is not to be looked at again.
            _ if self.source(named)?.is_some() => self.empty(named).map(|_| ())?,
            _ => {}
        }
        Ok(false)
    }

    /// What is to be done with what is here of a space that the old server does
    /// not list. If something of it could be deleted, that server is asked once
    /// more for the repo by its name: a list may leave something out, which is
    /// not that the account has deleted it.
    fn left_out(&self, space: SpaceRef<'_>) -> Result<Way, Trouble> {
        let way = self.way(space, None, false)?;
        if !matches!(way, Way::Clear | Way::Both) {
            return Ok(way);
        }
        let did = self.account.did.as_str();
        match head_there(self.old, space.as_str(), did)? {
            Some(there) if !has_nothing(&there) => Err(Trouble::This(format!(
                "{} leaves it out of its list of {did}'s spaces, and has a repo of {did}'s in it. \
                 Nothing of it was changed here",
                self.old.base
            ))),
            _ => Ok(way),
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
            // It is a record where it comes from, and can be had there.
            (Err(e @ SpaceError::Archive(ArchiveError::TooDeep(_))), None) => {
                Err(Trouble::This(format!(
                    "{e} Take that record out at {}, or give --leave-space {}",
                    self.old.base,
                    typed(space.as_str())
                )))
            }
            (Err(e), None) => Err(trouble(&e)),
        }
    }

    /// Deletes a space of the account's own here that the old server does not
    /// have any more: this move had brought it, or was told to.
    fn gone(&self, space: SpaceRef<'_>) -> Result<(), String> {
        let brought = self.is_brought(space)?;
        let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
        let Some(hosted) = hosted.filter(|_| self.is_own(space)) else {
            return Ok(());
        };
        self.store
            .space_deleted_meanwhile(&hosted, now_micros()?)
            .map_err(|e| e.to_string())?;
        self.empty(space)?;
        if brought {
            println!(
                "{space} has been deleted at {} since it was copied here, and is deleted here too",
                self.old.base
            );
        } else {
            println!(
                "{space} is not at {}, and is deleted here, as --replace-space asks",
                self.old.base
            );
        }
        Ok(())
    }

    /// Deletes what is here of the account's repo in a space, since the old
    /// server has nothing of it any more, and says so.
    fn clear(&self, space: SpaceRef<'_>) -> Result<(), String> {
        if self.empty(space)? {
            self.say_cleared(space);
        }
        Ok(())
    }

    /// Deletes it without a word; says whether there was anything.
    fn empty(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        self.store
            .space_repo_gone(self.account, space, now_micros()?)
            .map_err(|e| e.to_string())
    }

    /// Says that what was here of a space is deleted.
    fn say_cleared(&self, space: SpaceRef<'_>) {
        println!(
            "{space}: {} has nothing of {}'s in it any more, and what was here of it from before is \
             deleted here too",
            self.old.base, self.account.did
        );
    }

    /// The names of the spaces that this has to come by, whether or not the old
    /// server lists them: the account's own that are here and not deleted, those
    /// with something in them that came from elsewhere or went there, and those
    /// that were named to the command.
    fn here_or_named(&self) -> Result<BTreeSet<String>, String> {
        let mut names: BTreeSet<String> = self.replace.iter().chain(self.leave).cloned().collect();
        let did = self.account.did.as_str();
        let authority = solarpds_syntax::Did::new(did).map_err(|e| e.to_string())?;
        self.store
            .spaces_of(self.account, Some(authority), None, None, &mut |space| {
                names.insert(space.to_owned());
                true
            })
            .map_err(|e| e.to_string())?;
        self.store
            .spaces_with_source(self.account, &mut |space| {
                names.insert(space.to_owned());
            })
            .map_err(|e| e.to_string())?;
        Ok(names)
    }

    /// Whether anything is known here of a space: it is here, or was, or the
    /// account has a repo in it.
    fn was_here(&self, space: &str) -> Result<bool, String> {
        let space = SpaceRef::new(space).map_err(|e| e.to_string())?;
        let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
        Ok(hosted.is_some() || self.head(space)?.is_some())
    }

    /// Whether a space is the account's own. One that somebody else who lives
    /// here keeps is here too, and is nothing that a move of this one touches:
    /// only the account's repo in it is.
    fn is_own(&self, space: SpaceRef<'_>) -> bool {
        space.authority().as_str() == self.account.did
    }

    /// Whether a space of the account's own is here, and not deleted.
    fn here(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        if !self.is_own(space) {
            return Ok(false);
        }
        let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
        Ok(hosted.is_some_and(|hosted| hosted.policy().is_some()))
    }

    /// Whether the policy and the members of a space of the account's own were
    /// brought by this move.
    fn is_settled(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        Ok(self.is_own(space) && self.store.space_brought(space).map_err(|e| e.to_string())?)
    }

    /// Where the account's repo in a space stands here, if there is one.
    fn head(&self, space: SpaceRef<'_>) -> Result<Option<SpaceHead>, String> {
        self.store
            .space_head(self.account, space)
            .map_err(|e| e.to_string())
    }

    /// Whether there is anything here that the account wrote in a space.
    fn is_written(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        match self.head(space)? {
            Some(head) => self.store.space_written(&head).map_err(|e| e.to_string()),
            None => Ok(false),
        }
    }

    /// Whether nothing of the account's repo in a space has been copied: there
    /// is none, or only what is written in it from the policy and the members.
    fn is_empty(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        let head = self.head(space)?.map(|head| (head.rev, head.data));
        let from = self.source(space)?.or(head);
        Ok(from.is_none_or(|(rev, _)| rev.as_u64() == 0))
    }

    /// Where the repo here stood when it was copied, if a move did that, or when
    /// it went along with the account.
    fn source(&self, space: SpaceRef<'_>) -> Result<Option<Head>, String> {
        match self.head(space)? {
            Some(head) => self.store.space_source(&head).map_err(|e| e.to_string()),
            None => Ok(None),
        }
    }

    /// Whether this move has brought something of a space.
    fn is_brought(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        if self.is_settled(space)? {
            return Ok(true);
        }
        let head = self.head(space)?;
        let source = self.source(space)?;
        // One that went along has its own head for that.
        Ok(source.is_some_and(|(rev, _)| head.is_some_and(|head| head.rev != rev)))
    }

    /// A space this move has brought something of, if it has of any.
    fn brought(&self) -> Result<Option<String>, String> {
        for space in self.here_or_named()? {
            if self.is_brought(SpaceRef::new(&space).map_err(|e| e.to_string())?)? {
                return Ok(Some(space));
            }
        }
        Ok(None)
    }

    /// Whether the account comes straight home from the server it went to when it
    /// left here, so that what that has is what became of what went along: the
    /// identity that was kept here then names the server that the directory names
    /// now, and that is the one that is being asked. If it has been on to another
    /// since, that one may never have been given what is here.
    fn straight(&self) -> Result<bool, String> {
        if let Some(straight) = self.straight.get() {
            return Ok(*straight);
        }
        let went = kept_pds(self.store, self.account)?;
        let same = |went: String| self.state.pds().is_some_and(|now| same_address(now, &went));
        let straight = went.is_some_and(same)
            && (names(self.state, &self.old.base)
                || is_named(self.state, self.old).unwrap_or(false));
        Ok(*self.straight.get_or_init(|| straight))
    }

    /// Whether a space was named as one that is to stay as it is.
    fn is_to_stay(&self, space: SpaceRef<'_>) -> bool {
        self.leave.iter().any(|left| left == space.as_str())
    }

    /// Whether a space was named as one of which what is here is to go.
    fn is_to_go(&self, space: SpaceRef<'_>) -> bool {
        self.replace.iter().any(|named| named == space.as_str())
    }

    /// What is to be done with what is here of a space, where the account's repo
    /// in it at the old server is as `there`: `None` if it has none. `moved` is as
    /// in [`Arriving::copy`].
    ///
    /// A repo that is taken in is given a later revision here than it had there,
    /// so one that is a copy goes by what it was copied from.
    fn way(&self, space: SpaceRef<'_>, there: Option<Head>, moved: bool) -> Result<Way, String> {
        if self.is_to_stay(space) {
            return Ok(Way::Leave);
        }
        let own = self.is_own(space);
        let replace = !moved && self.is_to_go(space);
        let settled = self.is_settled(space)?;
        // The policy and the members would be replaced, whatever is in the repo.
        if self.here(space)? && !settled && !replace {
            return Ok(Way::Both);
        }
        let Some(head) = self.head(space)? else {
            return Ok(there.map_or(Way::Same, |_| Way::Bring));
        };
        let here = (head.rev, head.data);
        let source = self.store.space_source(&head).map_err(|e| e.to_string())?;
        let from = source.unwrap_or(here);
        if there == Some(from) {
            return Ok(Way::Same);
        }
        if !self.store.space_written(&head).map_err(|e| e.to_string())? {
            return Ok(there.map_or(Way::Same, |_| Way::Bring));
        }
        let went = source.is_some_and(|(rev, _)| rev == head.rev);
        if replace || settled || (source.is_some() && (!went || self.straight()?)) {
            return Ok(match there {
                None => Way::Clear,
                Some(there) if from.0 > there.0 && !replace => Way::Newer,
                Some(_) => Way::Bring,
            });
        }
        // What is here has not been seen by whoever wrote what is there, or
        // deleted it.
        Ok(match there.filter(|there| !has_nothing(there)) {
            Some((_, data)) if data == head.data => Way::Bring,
            Some((rev, _)) if source.is_none() && head.rev > rev => Way::Newer,
            // The members of a space of its own would be those from there.
            None if source.is_none() && !own => Way::Same,
            _ => Way::Both,
        })
    }

    /// Says that a space is left as it is, whether or not the old server has it.
    fn is_left(&self, space: SpaceRef<'_>, there: bool) -> String {
        if there {
            format!(
                "{space} is left at {}, as --leave-space asks; what is here of it stays as it is",
                self.old.base
            )
        } else {
            format!("{space} is left here as it is, as --leave-space asks")
        }
    }

    /// Says that what was copied of a space is gone where it came from.
    fn is_gone(&self, space: SpaceRef<'_>) -> String {
        format!(
            "{} has nothing of {}'s in {space} any more, and here there is still what it had: run \
             move-in again without --token to delete it here too",
            self.old.base, self.account.did
        )
    }

    /// Says that both servers have something of a space, and how to have which.
    fn both(&self, space: SpaceRef<'_>, there: Option<Head>) -> String {
        let (did, from) = (&self.account.did, &self.old.base);
        let live = self.here(space).unwrap_or(false);
        let named = typed(space.as_str());
        let theirs = if there.is_some_and(|there| !has_nothing(&there)) || live {
            "something else"
        } else {
            "nothing of it"
        };
        let export = if self.is_written(space).unwrap_or(true) {
            format!(
                ". `solarpds spaces export {} {did} {named} <file>` keeps the records that are \
                 here{}",
                typed(self.path),
                if live {
                    ", but not the policy or the members"
                } else {
                    ""
                }
            )
        } else {
            String::new()
        };
        let unfinished = if live {
            format!(
                ". If a move from here to {from} was never finished, run that move-out again first"
            )
        } else {
            String::new()
        };
        format!(
            "{did} has something in it here that did not come from {from}, and {from} has {theirs}. \
             Nothing of it was changed here{export}. Give --replace-space {named} to have what \
             {from} has take its place, or --leave-space {named} to keep what is here and leave \
             there what is there{unfinished}"
        )
    }
}

/// Whether a repo has no record in it.
fn has_nothing((_, data): &Head) -> bool {
    *data == SetHash::empty().data()
}

/// Says of an account that comes home without its spaces, or from a server that
/// has none, that what went along when it left is here as it was then; `None` if
/// nothing did, or there is nothing in it.
pub(super) fn as_it_left(
    store: &Store,
    account: &Account,
    from: &str,
) -> Result<Option<String>, String> {
    let mut all = Vec::new();
    store
        .spaces_with_source(account, &mut |space| all.push(space.to_owned()))
        .map_err(|e| e.to_string())?;
    let (mut named, mut count) = (Vec::new(), 0);
    for space in all {
        let at = SpaceRef::new(&space).map_err(|e| e.to_string())?;
        let Some(head) = store.space_head(account, at).map_err(|e| e.to_string())? else {
            continue;
        };
        let source = store.space_source(&head).map_err(|e| e.to_string())?;
        if source.is_some_and(|(rev, _)| rev == head.rev)
            && store.space_written(&head).map_err(|e| e.to_string())?
        {
            count += 1;
            if named.len() < NAMED {
                named.push(space);
            }
        }
    }
    let did = &account.did;
    Ok((count != 0).then(|| {
        format!(
            "what is here of {} is as it was when {did} left: what was changed or deleted at {from} \
             since is not known here",
            a_few(&named, count)
        )
    }))
}

/// Whether what the store said is of the archive it was given, or of the store.
fn trouble(e: &SpaceError) -> Trouble {
    match e {
        SpaceError::Store(e) => Trouble::All(e.to_string()),
        other => Trouble::This(other.to_string()),
    }
}
