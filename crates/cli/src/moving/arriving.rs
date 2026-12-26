//! What an account has in spaces, on its way in from the server it leaves: the
//! policy and the members of those that are its own, its repo in each, and the
//! blobs those name.
//!
//! All of it can be done again at any time, and is when a move is run again: a
//! repo that is here as the old server has it is left alone, and a blob that is
//! here is not asked for.
//!
//! An account that was here before may have left something here, and written or
//! deleted something else since. What is to be done with each space is decided
//! before anything of it is changed, by [`way`]: what has not been changed here
//! since it was the same there gives way to what the old server has now, also
//! where that is nothing. Where it cannot be told, the account's owner is asked.

use super::asked::{what_is_here, what_is_there};
use super::into::take_blob;
use super::listed::{Head, Heard, Listed, each_space, side_there};
use super::remote::{Failed, Remote, object, text_of};
use super::same::{Going, Side, Way, same_now, way};
use super::{Few, known_as, space_of, typed};
use crate::{draw_key, now_micros};
use solarpds_drisl::{Cid, Value};
use solarpds_fetch::Opened;
use solarpds_repo::plc::State;
use solarpds_repo::{Curve, SigningKey};
use solarpds_server::identity::unended;
use solarpds_store::space::{
    ArchiveError, CameFrom, ON_ITS_WAY, OnList, SameAt, Settings, SpaceError, SpaceHead,
    nothing_written,
};
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::fmt;
use std::fs::File;
use std::io::Seek;
use std::time::Duration;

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
    /// What the account's DID was while it was somewhere else, which is now if
    /// it names no server here yet.
    pub(super) state: &'a State,
    /// The spaces in which what the old server has is to take the place of what
    /// is here, whatever that is.
    pub(super) replace: &'a [String],
    /// The spaces that are to stay as they are, at both.
    pub(super) leave: &'a [String],
    /// The old server's address as the identity names it, once that has been
    /// asked: see [`Arriving::server`].
    pub(super) server: OnceCell<String>,
}

/// What came of copying.
#[derive(Debug, Default)]
pub(super) struct Copied {
    /// How many spaces the old server has for the account; `None` if it is from
    /// before there were any.
    pub(super) spaces: Option<usize>,
    /// How many of them are here now.
    pub(super) here: usize,
    /// How many of them were named as ones to be left there.
    pub(super) left: usize,
    /// Those of them that could not be copied.
    pub(super) failed: Few,
    /// Those of these that are here all the same, from before.
    pub(super) stale: Few,
    /// And those that are not.
    pub(super) absent: Few,
}

impl Copied {
    /// Says what came of one space, and counts it if it failed. What stops
    /// everything is an error. Gives whether anything was copied.
    fn count(
        &mut self,
        did: &str,
        space: &str,
        brought: Result<bool, Trouble>,
    ) -> Result<bool, String> {
        match brought {
            Ok(true) => {
                println!("copied what {did} has in {space}");
                return Ok(true);
            }
            Ok(false) => {}
            Err(Trouble::All(why)) => return Err(format!("{space}: {why}")),
            Err(Trouble::This(why)) => {
                println!("{space} was not copied: {why}");
                self.failed.add(space);
            }
        }
        Ok(false)
    }

    /// Notes of a space that could not be copied whether it is here all the same.
    fn missed(&mut self, space: &str, here: bool) {
        let which = if here {
            &mut self.stale
        } else {
            &mut self.absent
        };
        which.add(space);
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

/// A space that has been looked at, here and at the old server.
struct Seen {
    /// What is here.
    here: Side,
    /// What is there.
    there: Side,
    /// When it was last the same at another server.
    known: Option<SameAt>,
    /// What is to be done with it.
    way: Way,
    /// Whether that is only so because it was asked for by name.
    named: bool,
    /// The settings that are there, as they came, if it is the account's own.
    settings: Option<File>,
    /// What the old server may have heard since it gave those is no older than this,
    /// if it is the account's own.
    since: Option<Tid>,
    /// Whom that server had on its list of those who write in it just before, if it is
    /// the account's own, and when it was asked: see [`Arriving::listed`]. Or why it did
    /// not say.
    listed: Result<(u64, Vec<OnList>), String>,
}

/// Why the list of those who write in a space did not come.
enum AskedInVain {
    /// It could not be asked for from here.
    Never(String),
    /// What the old server said, or did not.
    Failed(Failed),
}

impl From<String> for AskedInVain {
    fn from(why: String) -> AskedInVain {
        AskedInVain::Never(why)
    }
}

impl From<Failed> for AskedInVain {
    fn from(failed: Failed) -> AskedInVain {
        AskedInVain::Failed(failed)
    }
}

/// How many pages are asked for of the list of those who write in a space. A server
/// keeps some ten thousand of them, a thousand to a page.
const MOST_PAGES: usize = 20;

/// A key that a credential for a space is made out to, for as long as it takes to ask.
fn passing_key() -> Result<SigningKey, String> {
    draw_key(|secret| SigningKey::from_bytes(Curve::P256, secret).ok())
}

/// One who is on such a list, or was.
fn on_list(one: &Value) -> Option<OnList> {
    let rev = |name| text_of(one, name).and_then(|rev| Tid::parse(rev).ok());
    Some(OnList {
        did: Did::new(text_of(one, "repo")?).ok()?.as_str().to_owned(),
        repo_rev: rev("repoRev"),
        space_rev: rev("spaceRev")?,
    })
}

impl Arriving<'_> {
    /// Copies all of it, saying what it does. A space of which something fails
    /// is named, and the others are copied all the same; what stops everything
    /// is an error.
    ///
    /// `moved` is whether the account's identity names this server already. Then
    /// nothing is deleted here because the old server has nothing of it any more: it
    /// is not that server that says what the account has. It is named.
    pub(super) fn copy(&mut self, moved: bool) -> Result<Copied, String> {
        let (old, did, left) = (self.old, self.account.did.as_str(), self.leave);
        let mut copied = Copied::default();
        let mut unlisted = self.here_or_named()?;
        let heard = each_space(old, did, left, &mut |listed| {
            unlisted.remove(&listed.space);
            let failed = copied.failed.all;
            copied.count(did, &listed.space, self.bring(listed, moved))?;
            let here = self.is_here(listed.space()?)?;
            if copied.failed.all != failed {
                copied.missed(&listed.space, here);
            } else if left.contains(&listed.space) {
                copied.left += 1;
            } else if here {
                copied.here += 1;
            }
            Ok(())
        })?;
        for space in self.replace.iter().chain(left).filter(|_| !moved) {
            if unlisted.contains(space) && !self.was_here(space)? {
                return Err(format!(
                    "nothing is known of {space}, which was named to this command: {} has no such \
                     space of {did}'s, and there is none here. No code has been asked for",
                    old.base
                ));
            }
        }
        let Heard::All(mut spaces) = heard else {
            return Ok(copied);
        };
        for space in &unlisted {
            // One that its list leaves out, and that was named or known here.
            let failed = copied.failed.all;
            if copied.count(did, space, self.unlisted(space, moved))? {
                spaces += 1;
                copied.here += 1;
            } else if copied.failed.all != failed {
                copied.missed(space, self.is_here(space_of(space)?)?);
            }
        }
        copied.spaces = Some(spaces);
        Ok(copied)
    }

    /// Whether what the old server has is still what was copied here; if not,
    /// the error says what is not, and what to do. The policy, the members and
    /// the writers of the account's own spaces are copied once more meanwhile:
    /// others write in them all the time, which is no reason to begin again.
    pub(super) fn check(&mut self) -> Result<(), String> {
        let (old, did, left) = (self.old, self.account.did.as_str(), self.leave);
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
            if self.is_to_stay(space) {
                self.say_it_is_left(space, true)?;
                return Ok(());
            }
            let without = |why| without(&listed.space, why);
            let head = listed.head.clone().map_err(without)?;
            let seen = self
                .look(space, Some(head), false)
                .map_err(|e| without(e.into()))?;
            self.is_still(space, seen, &without)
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
            let named = space_of(space)?;
            if left.contains(space) {
                self.say_it_is_left(named, false)?;
                continue;
            }
            let without = |why| without(space, why);
            let Some(seen) = self.left_out(named, false).map_err(|e| without(e.into()))? else {
                continue;
            };
            // One that was brought by its name is as it was brought.
            if !seen.is_gone() && seen.way != Way::Same {
                return Err(without(self.leaves_out(named).into()));
            }
            self.is_still(named, seen, &without)?;
        }
        Ok(())
    }

    /// Whether a space is here as this move is to have it; if not, the error says
    /// what is to be done, or is what `without` makes of a fault. If only others
    /// have been at it since it was copied, that is copied once more.
    fn is_still(
        &mut self,
        space: SpaceRef<'_>,
        seen: Box<Seen>,
        without: &dyn Fn(String) -> String,
    ) -> Result<(), String> {
        let (did, from) = (&self.account.did, &self.old.base);
        let again = "run move-in again without --token to copy it again";
        let gone = seen.is_gone();
        match seen.way {
            Way::Ask => {
                return Err(format!(
                    "{space}: {}. Run move-in again without --token",
                    self.both(space, &seen)?
                ));
            }
            Way::Theirs if gone && seen.here.is_live() => {
                return Err(format!(
                    "{space} has been deleted at {from} since it was copied here: run move-in \
                     again without --token to delete it here too"
                ));
            }
            Way::Theirs if seen.is_cleared() && seen.here.is_written() => {
                return Err(format!(
                    "{from} has nothing of {did}'s in {space} any more, and here there is still \
                     what it had: run move-in again without --token to delete it here too"
                ));
            }
            Way::Theirs if !gone && !seen.is_copied() => {
                return Err(format!(
                    "what {did} has in {space} at {from} has not been copied here: {again}"
                ));
            }
            Way::Theirs if !gone && !seen.is_same_repo() => {
                return Err(format!(
                    "{did} has been written to in {space} at {from} since it was copied here; the \
                     copy here would lose that: {again}"
                ));
            }
            Way::Theirs | Way::Same | Way::Ours => {}
        }
        self.take(space, seen, false)
            .map(|_| ())
            .map_err(|e| without(e.into()))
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
            let named = space_of(&space)?;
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
    /// there; says whether there was anything to copy.
    fn bring(&mut self, listed: &Listed, moved: bool) -> Result<bool, Trouble> {
        let space = listed.space()?;
        if self.is_to_stay(space) {
            self.say_it_is_left(space, true)?;
            return Ok(false);
        }
        let head = listed.head.clone().map_err(Trouble::This)?;
        let mut seen = self.look(space, Some(head), moved)?;
        // Once the move is made nothing here is replaced: it may be nowhere else by then.
        if !moved && self.is_to_go(space) {
            seen.replace();
        }
        self.take(space, seen, moved)
    }

    /// Sees to a space that is here, or was named, and that the old server does
    /// not list; says whether something was copied. `moved` is as in
    /// [`Arriving::copy`].
    fn unlisted(&mut self, space: &str, moved: bool) -> Result<bool, Trouble> {
        let named = space_of(space)?;
        if self.is_to_stay(named) {
            self.say_it_is_left(named, false)?;
            return Ok(false);
        }
        let Some(mut seen) = self.left_out(named, moved)? else {
            return Ok(false);
        };
        // Once the move is made there is no other run that could be told to have it.
        if !moved {
            if self.is_to_go(named) {
                seen.replace();
            } else if !seen.is_gone() {
                return Err(self.leaves_out(named));
            }
        }
        self.take(named, seen, moved)
    }

    /// Looks at a space that the old server does not list. It is asked for it by
    /// name: a list may leave something out, which is not that the account has
    /// deleted it. `None` if there is nothing of it here that could go. `moved` is as in
    /// [`Arriving::copy`].
    fn left_out(&self, space: SpaceRef<'_>, moved: bool) -> Result<Option<Box<Seen>>, Trouble> {
        let (here, known) = Side::here(self.store, self.account, space)?;
        let was = known.is_some_and(|known| known.here != nothing_written());
        if !here.is_live() && !here.is_written() && !was && !self.is_to_go(space) {
            return Ok(None);
        }
        self.look(space, None, moved).map(Some)
    }

    /// The fault of a list that leaves out a space of which the old server says,
    /// when it is asked for it, that it has something.
    fn leaves_out(&self, space: SpaceRef<'_>) -> Trouble {
        let did = &self.account.did;
        Trouble::This(format!(
            "{} leaves it out of its list of {did}'s spaces, and has {}. Nothing of it was changed \
             here. Give --replace-space {} to have what is there all the same",
            self.old.base,
            if self.is_own(space) {
                "it".to_owned()
            } else {
                format!("a repo of {did}'s in it")
            },
            typed(space.as_str())
        ))
    }

    /// Looks at a space, and decides on it. `head` is what the old server's list
    /// says of the account's repo in it, if it names it. `moved` is as in
    /// [`Arriving::copy`].
    fn look(
        &self,
        space: SpaceRef<'_>,
        head: Option<Option<Head>>,
        moved: bool,
    ) -> Result<Box<Seen>, Trouble> {
        // Before that server is asked: what it hears after that is not in what it gives.
        let since = if self.is_own(space) {
            let since = self.store.space_copy_since(space, now_micros()?);
            Some(since.map_err(|e| e.to_string())?)
        } else {
            None
        };
        // And this before its archive, so that whoever writes in between is in that.
        let listed = if self.is_own(space) && !moved {
            self.listed(space)?
        } else {
            // Once the move is made that server takes no word of the account for it.
            Ok((0, Vec::new()))
        };
        let (there, settings) = side_there(self.old, space, &self.account.did, self.store, head)?;
        let (here, known) = Side::here(self.store, self.account, space)?;
        let mut way = way(Going::In, &here, &there, known.as_ref(), self.server()?);
        // What is here may be all there is left of it.
        let last = there.is_nothing() && (here.is_live() || here.is_written());
        if last && way == Way::Theirs && !self.is_deleted(space)? {
            way = Way::Ours;
        }
        Ok(Box::new(Seen {
            here,
            there,
            known,
            way,
            named: false,
            settings,
            since,
            listed,
        }))
    }

    /// Whom the old server has on its list of those who write in one of the account's own
    /// spaces, with those who were taken out of it. Its archive need not say who was, and
    /// the reference's does not. Then whoever was and has an account here would be let in
    /// again by what they had written before.
    ///
    /// It is told to those who follow the space, so it is asked as they do. If it will not
    /// say, as it will not where the policy lets in only some apps, the space comes
    /// without it, and why is given instead. So it does if that server is busy or ill, or
    /// gives no answer that can be read, once it has been asked a few times: nothing else
    /// of a move is asked like this, and what stands before that server may let through
    /// all but this. If it cannot be reached at all, the next question shows that.
    ///
    /// With it goes when it was asked for: whoever is on it and not in the archive was
    /// taken out after that.
    fn listed(&self, space: SpaceRef<'_>) -> Result<Result<(u64, Vec<OnList>), String>, Trouble> {
        let mut waits = [1, 2].into_iter();
        loop {
            let asked = now_micros()?;
            let why = match self.ask_who_writes(space) {
                Ok(all) => return Ok(Ok((asked, all))),
                Err(AskedInVain::Never(why)) => return Err(why.into()),
                Err(AskedInVain::Failed(why)) => why,
            };
            let again = why.may_pass() || why.status.is_none();
            let wait = waits.next().filter(|_| again);
            let Some(wait) = wait else {
                return Ok(Err(why.words));
            };
            std::thread::sleep(Duration::from_secs(wait));
        }
    }

    /// Asks once for that list.
    fn ask_who_writes(&self, space: SpaceRef<'_>) -> Result<Vec<OnList>, AskedInVain> {
        // Made for this, and not kept.
        let key = passing_key()?;
        let let_in = self.follow(space, &key.public().to_did_key())?;
        // Without one the list is refused, with its own words.
        let credential = text_of(&let_in, "credential").unwrap_or_default();
        let mut all = Vec::new();
        let mut after = String::new();
        // As many as are kept of a space, a thousand to a page. That page may be shorter,
        // and the last has nobody on it.
        for _ in 0..MOST_PAGES {
            let mut query = vec![("space", space.as_str()), ("limit", "1000")];
            if !after.is_empty() {
                query.push(("cursor", &after));
            }
            let page = self.old.get_in_space(
                "com.atproto.space.listWriters",
                &query,
                (credential, &key),
                space.authority().as_str(),
            )?;
            let Some(Value::Array(some)) = page.get("repos") else {
                break;
            };
            all.extend(some.iter().filter_map(on_list));
            match text_of(&page, "cursor") {
                Some(next) if !some.is_empty() && next > after.as_str() => {
                    next.clone_into(&mut after)
                }
                _ => break,
            }
        }
        Ok(all)
    }

    /// Asks the old server for what somebody needs who follows one of the account's own
    /// spaces, with this key. If that is refused for want of the token that had to be asked
    /// for before, and that server was only busy then, that is why.
    fn follow(&self, space: SpaceRef<'_>, key: &str) -> Result<Value, Failed> {
        let text = |text: &str| Value::Text(text.to_owned());
        let mut ask = vec![
            ("space", text(space.as_str())),
            ("credentialKey", text(key)),
        ];
        let query = [("space", space.as_str())];
        let told = self.old.get("com.atproto.space.getDelegationToken", &query);
        // Not every space needs one.
        if let Some(token) = told.as_ref().ok().and_then(|told| text_of(told, "token")) {
            ask.push(("delegationToken", text(token)));
        }
        let nsid = "com.atproto.space.authorizeSpaceSync";
        self.old.post(nsid, &object(ask)).map_err(|why| match told {
            Err(first) if first.may_pass() && !why.is("SpaceDeleted") => first,
            _ => why,
        })
    }

    /// Whether what the old server has nothing of was deleted there. A server that
    /// was put back to a copy from before a space was made has nothing of it either.
    /// Of one of the account's own it tells the two apart to those who follow the
    /// space, so it is asked as they do. In any other it need not keep a repo that
    /// has nothing in it any more, and nobody can tell.
    fn is_deleted(&self, space: SpaceRef<'_>) -> Result<bool, Trouble> {
        if !self.is_own(space) {
            return Ok(true);
        }
        match self.follow(space, &passing_key()?.public().to_did_key()) {
            Err(e) if e.status.is_none() => Err(e.into()),
            Err(e) => Ok(e.is("SpaceDeleted")),
            Ok(_) => Ok(false),
        }
    }

    /// Does with a space what is to be done with it; says whether anything was
    /// copied. `moved` is as in [`Arriving::copy`].
    fn take(
        &mut self,
        space: SpaceRef<'_>,
        mut seen: Box<Seen>,
        moved: bool,
    ) -> Result<bool, Trouble> {
        let (did, from) = (&self.account.did, &self.old.base);
        match seen.way {
            Way::Ask if moved => Err(Trouble::This(format!(
                "it is not known here which is the later, what is here or what {from} has, and what \
                 is here is left"
            ))),
            Way::Ask => Err(Trouble::This(self.both(space, &seen)?)),
            Way::Ours => {
                self.settings_too(space, &mut seen)?;
                if seen.there.is_left_over() {
                    if seen.here.is_live() || seen.here.is_written() {
                        println!(
                            "{space} is not at {from} any more, and was not deleted there: it was \
                             taken to another server from there. What is here of it is left as it is"
                        );
                    }
                } else if seen.here.settings == Settings::Deleted {
                    println!(
                        "{space} was deleted here, and {from} still has it: it is left there, and \
                         stays deleted here"
                    );
                } else if !seen.there.is_nothing() {
                    println!(
                        "what {did} has in {space} is newer here than at {from}, and is left as it is"
                    );
                } else if seen.here.is_live() {
                    println!(
                        "{space} is here, and not at {from}: it is left as it is, and is {did}'s \
                         again once the move is done"
                    );
                } else if seen.here.is_written() {
                    println!(
                        "what {did} has in {space} is here, and not at {from}: it is left as it is"
                    );
                }
                Ok(false)
            }
            Way::Theirs if seen.is_gone() => {
                if !moved {
                    self.gone(space, &seen)?;
                } else if seen.here.is_live() || seen.here.is_written() {
                    self.say_it_stays(space, false);
                }
                Ok(false)
            }
            Way::Same | Way::Theirs => self.have(space, seen, moved),
        }
    }

    /// Has a space here as the old server has it; says whether anything of it was
    /// copied. `moved` is as in [`Arriving::copy`].
    fn have(
        &mut self,
        space: SpaceRef<'_>,
        mut seen: Box<Seen>,
        moved: bool,
    ) -> Result<bool, Trouble> {
        if moved && seen.is_cleared() && seen.here.is_written() {
            return self.stays(space, seen);
        }
        let follows = !seen.is_same_repo();
        let clears = follows && seen.is_cleared() && seen.here.is_written();
        let comes = follows && !clears && seen.there.repo.is_some();
        // Who is let in there now reads whatever is here once the settings are. So
        // those wait until the repo is known to be good, which is then twice on the
        // disk for a while.
        let whole = if comes && self.is_own(space) {
            Some(self.fetch_repo(space)?)
        } else {
            None
        };
        // The space before the repo, which needs it here: some of what is in the
        // authority's own is written from the policy and the members.
        let mut new = self.bring_settings(space, &mut seen, follows)?;
        if clears {
            self.clear(space)?;
        } else if comes {
            let own = self.is_own(space);
            self.bring_repo(space, whole)
                .map_err(|why| if own { self.only_half(why, moved) } else { why })?;
            new = true;
        }
        self.settle(space, &seen.there)?;
        Ok(new)
    }

    /// The fault of a repo that has not gone in after its space's policy and members
    /// had, as where there is no more room: what is here of it is from before still, and
    /// whoever is let in there now reads that. `moved` is as in [`Arriving::copy`].
    fn only_half(&self, why: Trouble, moved: bool) -> Trouble {
        let on = if moved {
            "look with an app at who is in it before writing in it"
        } else {
            "once that is put right, run this same command again, which goes on from there"
        };
        let half = |why: String| {
            format!(
                "{}. Its policy and members are here from {} by now, and what is written in it \
                 there is not: {on}",
                unended(&why),
                self.old.base
            )
        };
        match why {
            Trouble::All(why) => Trouble::All(half(why)),
            Trouble::This(why) => Trouble::This(half(why)),
        }
    }

    /// Leaves what the account wrote in a space, once the move is made, though the old
    /// server has nothing of it any more. If the policy or the members were changed
    /// there too, those stay as they are here as well: who has been let in since would
    /// read what was deleted there first. As [`Arriving::have`].
    fn stays(&self, space: SpaceRef<'_>, mut seen: Box<Seen>) -> Result<bool, Trouble> {
        let new = seen.there.is_live() && !seen.here.is_live();
        let same = self.settings_too(space, &mut seen)?;
        self.say_it_stays(space, !same);
        Ok(new)
    }

    /// Says that what is here of a space stays though the old server has nothing of
    /// it any more. Once the move is made it is not that server that says what the
    /// account has. `changed` is whether it has another policy or other members there.
    fn say_it_stays(&self, space: SpaceRef<'_>, changed: bool) {
        let from = &self.old.base;
        let look = if changed {
            format!(
                ". Its policy and members are here as they were copied: those at {from} have been \
                 changed since, and are not here, so look with an app at who is in the space before \
                 writing in it"
            )
        } else {
            String::new()
        };
        println!(
            "{from} has nothing of {}'s in {space} any more, and what is here of it is live here \
             again: delete it here with an app if it is to go{look}",
            self.account.did
        );
    }

    /// Has the settings of a space of which the repo here is to stay as the old
    /// server has them, if there is nothing here that they would take the place
    /// of; says whether they are. Those are the same, but who has written in it since
    /// is not.
    fn settings_too(&self, space: SpaceRef<'_>, seen: &mut Seen) -> Result<bool, Trouble> {
        let same = seen.here.settings == Settings::Not || seen.here.settings == seen.there.settings;
        if same {
            self.bring_settings(space, seen, false)?;
        }
        Ok(same)
    }

    /// Brings the policy, the members and the writers of a space, if it is one of
    /// the account's own that is there; says whether it was not here. `follows` is
    /// whether the repo is to come too.
    fn bring_settings(
        &self,
        space: SpaceRef<'_>,
        seen: &mut Seen,
        follows: bool,
    ) -> Result<bool, Trouble> {
        let Some(settings) = &mut seen.settings else {
            return Ok(false);
        };
        let from = CameFrom {
            server: self.server()?,
            repo_follows: follows,
            since: seen.since,
            listed: seen.listed.as_ref().ok().map(|(at, all)| (*at, &all[..])),
        };
        let (_, named) = self
            .store
            .space_meta_import_from(self.account, space, settings, from, now_micros()?)
            .map_err(|e| trouble(&e))?;
        if let (Err(why), false) = (&seen.listed, named) {
            println!(
                "{} did not say whether anybody was taken off the list of those who write in \
                 {space} ({why}): if somebody was who may still write there, see that they are \
                 not on it here",
                self.old.base
            );
        }
        Ok(!seen.here.is_live())
    }

    /// Keeps that a space is the same here now as at the old server, if there is
    /// anything of it, and that is not known already.
    fn settle(&self, space: SpaceRef<'_>, there: &Side) -> Result<(), String> {
        let (here, known) = Side::here(self.store, self.account, space)?;
        let nothing = !here.is_live() && !here.is_written() && there.repo.is_none();
        if (nothing && known.is_none()) || (self.is_own(space) && here.settings == Settings::Not) {
            return Ok(());
        }
        let now = same_now(&here, there, self.server()?, false);
        if known.as_ref() == Some(&now) {
            return Ok(());
        }
        self.store
            .space_same_keep(self.account, space, &now)
            .map_err(|e| e.to_string())
    }

    /// Asks for the account's repo in a space.
    fn open_repo(&self, space: SpaceRef<'_>) -> Result<Opened, Trouble> {
        let query = [
            ("space", space.as_str()),
            ("repo", self.account.did.as_str()),
        ];
        Ok(self.old.open("com.atproto.space.getRepo", &query)?)
    }

    /// Has the account's repo in a space in a file, whole and good, with nothing
    /// changed here yet.
    fn fetch_repo(&self, space: SpaceRef<'_>) -> Result<File, Trouble> {
        let mut answer = self.open_repo(space)?;
        let ill = |e: std::io::Error| Trouble::All(e.to_string());
        let mut file = self.store.scratch().map_err(|e| e.to_string())?;
        let copied = std::io::copy(&mut answer.body, &mut file);
        if let Some(failure) = answer.body.failure() {
            return Err(cut_short(&failure));
        }
        copied.map_err(ill)?;
        file.rewind().map_err(ill)?;
        self.store
            .space_repo_fits(self.account, space, &mut file, now_micros()?)
            .map_err(|e| self.no_good(space, &e))?;
        file.rewind().map_err(ill)?;
        Ok(file)
    }

    /// Copies the account's repo in a space, in the place of what is here of it:
    /// from this file, if it has been fetched, or else as it comes.
    fn bring_repo(&mut self, space: SpaceRef<'_>, whole: Option<File>) -> Result<(), Trouble> {
        let server = self.server()?.to_owned();
        let now = now_micros()?;
        let (taken, failure) = if let Some(mut file) = whole {
            let taken =
                self.store
                    .space_import_repo_from(self.account, space, &mut file, &server, now);
            (taken, None)
        } else {
            let mut answer = self.open_repo(space)?;
            let taken = self.store.space_import_repo_from(
                self.account,
                space,
                &mut answer.body,
                &server,
                now,
            );
            (taken, answer.body.failure())
        };
        match (taken, failure) {
            (Ok(_), _) => Ok(()),
            (Err(_), Some(failure)) => Err(cut_short(&failure)),
            (Err(e), None) => Err(self.no_good(space, &e)),
        }
    }

    /// The fault of an archive that is not taken in here, or of the store.
    fn no_good(&self, space: SpaceRef<'_>, e: &SpaceError) -> Trouble {
        // It is a record where it comes from, and can be had there.
        if let SpaceError::Archive(ArchiveError::TooDeep(_)) = e {
            return Trouble::This(format!(
                "{e} Take that record out at {}, or give --leave-space {}",
                self.old.base,
                typed(space.as_str())
            ));
        }
        trouble(e)
    }

    /// Deletes what is here of a space, of which the old server has nothing any
    /// more, and says so.
    fn gone(&self, space: SpaceRef<'_>, seen: &Seen) -> Result<(), String> {
        let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
        let Some(hosted) = hosted.filter(|_| seen.here.is_live()) else {
            return self.clear(space);
        };
        self.store
            .space_deleted_meanwhile(&hosted, self.server()?, now_micros()?)
            .map_err(|e| e.to_string())?;
        let from = &self.old.base;
        if seen.named {
            println!("{space} is not at {from}, and is deleted here, as --replace-space asks");
        } else {
            println!(
                "{space} has been deleted at {from} since it was copied here, and is deleted here \
                 too"
            );
        }
        Ok(())
    }

    /// Deletes what is here of the account's repo in a space, since the old
    /// server has nothing of it any more, and says so.
    fn clear(&self, space: SpaceRef<'_>) -> Result<(), String> {
        let cleared = self
            .store
            .space_repo_gone(self.account, space, self.server()?, now_micros()?)
            .map_err(|e| e.to_string())?;
        if cleared {
            println!(
                "{space}: {} has nothing of {}'s in it any more, and what was here of it from \
                 before is deleted here too",
                self.old.base, self.account.did
            );
        }
        Ok(())
    }

    /// The names of the spaces that this has to come by, whether or not the old
    /// server lists them: those of which there is anything here, or was when they
    /// were last the same there, and those that were named to the command.
    fn here_or_named(&self) -> Result<BTreeSet<String>, String> {
        let mut names = BTreeSet::new();
        for named in self.replace.iter().chain(self.leave) {
            names.insert(named.clone());
        }
        self.store
            .spaces_here(self.account, &mut |space| {
                names.insert(space.to_owned());
            })
            .map_err(|e| e.to_string())?;
        Ok(names)
    }

    /// Whether anything is known here of a space: it is here, whoever's it is, or
    /// was, or the account has a repo in it.
    fn was_here(&self, space: &str) -> Result<bool, String> {
        let space = space_of(space)?;
        let (here, known) = Side::here(self.store, self.account, space)?;
        let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
        Ok(hosted.is_some() || here.repo.is_some() || known.is_some())
    }

    /// Whether a space is here as far as it is the account's: the space, if it is its
    /// own, and its repo in any other.
    fn is_here(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        if !self.is_own(space) {
            return Ok(self.head(space)?.is_some());
        }
        let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
        Ok(hosted.is_some_and(|hosted| hosted.policy().is_some()))
    }

    /// Whether a space is the account's own. One that somebody else who lives
    /// here keeps is here too, and is nothing that a move of this one touches:
    /// only the account's repo in it is.
    fn is_own(&self, space: SpaceRef<'_>) -> bool {
        space.authority().as_str() == self.account.did
    }

    /// Where the account's repo in a space stands here, if there is one.
    fn head(&self, space: SpaceRef<'_>) -> Result<Option<SpaceHead>, String> {
        self.store
            .space_head(self.account, space)
            .map_err(|e| e.to_string())
    }

    /// A space of which this move has brought something from the old server, if
    /// it has of any.
    fn brought(&self) -> Result<Option<String>, String> {
        let server = self.server()?;
        for space in self.here_or_named()? {
            let (here, known) = Side::here(self.store, self.account, space_of(&space)?)?;
            let from_there = known.is_some_and(|known| !known.went && known.server == server);
            if from_there && (here.is_live() || here.is_written()) {
                return Ok(Some(space));
            }
        }
        Ok(None)
    }

    /// The old server's address as the account's identity names it, by which it
    /// is known when what is here was last the same there. It may be asked at
    /// another. Nothing if the identity names another server: that one is where the
    /// account is, and whatever is at this one may be from long before, or it may
    /// never have been given what is here.
    fn server(&self) -> Result<&str, Failed> {
        if let Some(server) = self.server.get() {
            return Ok(server);
        }
        let named = known_as(self.state, self.old)?;
        Ok(self.server.get_or_init(|| named))
    }

    /// Whether a space was named as one that is to stay as it is.
    fn is_to_stay(&self, space: SpaceRef<'_>) -> bool {
        self.leave.iter().any(|left| left == space.as_str())
    }

    /// Whether a space was named as one of which what is here is to go.
    fn is_to_go(&self, space: SpaceRef<'_>) -> bool {
        self.replace.iter().any(|named| named == space.as_str())
    }

    /// Says that a space is left as it is, whether or not the old server has it.
    fn say_it_is_left(&self, space: SpaceRef<'_>, there: bool) -> Result<(), String> {
        let from = &self.old.base;
        if there {
            println!(
                "{space} is left at {from}, as --leave-space asks; what is here of it stays as it is"
            );
        } else {
            println!("{space} is left here as it is, as --leave-space asks");
        }
        let (here, known) = Side::here(self.store, self.account, space)?;
        if is_half(&here, known.as_ref()) {
            println!("{}", of_half(&space, from, &self.account.did));
        }
        Ok(())
    }

    /// Says what both servers have of a space, and how to have which.
    fn both(&self, space: SpaceRef<'_>, seen: &Seen) -> Result<String, String> {
        let (did, from) = (&self.account.did, &self.old.base);
        let named = typed(space.as_str());
        let theirs = what_is_there(from, did, &seen.here, &seen.there);
        let unread = format!("where nobody can read it once {did} is deactivated there");
        if seen.here.settings == Settings::Deleted {
            return Ok(format!(
                "{did} deleted it here, and what {from} has is from before or changed since: \
                 {theirs}. Nothing of it was changed here. Give --replace-space {named} to have it \
                 here again as {from} has it, or --leave-space {named} to leave it deleted here and \
                 leave there what is there, {unread}"
            ));
        }
        let ours = what_is_here(self.store, self.account, space, &seen.here)?;
        let live = seen.here.is_live();
        let export = if seen.here.is_written() {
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
        // Nothing takes the place of what is here where nothing is there, and whoever
        // is asked is to read that.
        let goes = seen.is_cleared() && seen.here.is_written();
        let (unknown, replace, leave) = if goes && !seen.there.is_live() {
            (
                "whether what is here has ever been there",
                "have what is here deleted".to_owned(),
                "keep it".to_owned(),
            )
        } else {
            (
                "which of the two is the later, or whether one has all that the other has",
                if goes {
                    format!(
                        "have what {did} wrote in it here deleted, and the policy and the members as \
                         {from} has them"
                    )
                } else {
                    format!("have what {from} has take the place of what is here")
                },
                format!("keep what is here and leave there what is there, {unread}"),
            )
        };
        Ok(format!(
            "{did} has something in it here, and it is not known here {unknown}: {ours}; {theirs}. \
             Nothing of it was changed here{export}. Give --replace-space {named} to {replace}, or \
             --leave-space {named} to {leave}"
        ))
    }
}

impl Seen {
    /// Has what is there take the place of what is here, whatever that is.
    fn replace(&mut self) {
        if !matches!(self.way, Way::Same | Way::Theirs) {
            (self.way, self.named) = (Way::Theirs, true);
        }
    }

    /// Whether there is nothing of it there: no space, if it is the account's own,
    /// and no repo in any other.
    fn is_gone(&self) -> bool {
        self.there.settings == Settings::Deleted || self.there.is_nothing()
    }

    /// Whether the account has nothing in it there.
    fn is_cleared(&self) -> bool {
        !self.there.is_written()
    }

    /// Whether the account has written the same in it at both.
    fn is_same_repo(&self) -> bool {
        self.here.has_written_as(&self.there, self.known.as_ref())
    }

    /// Whether a move that is not finished has brought all of it here.
    fn is_copied(&self) -> bool {
        let came = self
            .known
            .as_ref()
            .is_some_and(|known| !known.went && known.there.is_some());
        came && (!self.there.is_live() || self.here.is_live())
    }
}

/// Whether a run that stopped has brought the policy and the members of a space of the
/// account's own, and what is written in it here is from before that.
fn is_half(here: &Side, known: Option<&SameAt>) -> bool {
    let to_come = |known: &SameAt| !known.went && known.there.is_none() && known.here != ON_ITS_WAY;
    here.is_live() && here.is_written() && known.is_some_and(to_come)
}

/// Says that of these, which are left as they are now.
fn of_half(spaces: &dyn fmt::Display, from: &str, did: &str) -> String {
    format!(
        "an earlier run had brought the policy and the members of {spaces} from {from}, and not \
         what is written there: whoever was let in there since can read what is here from before \
         once {did} is active here. Have it come along after all, or look with an app then at who \
         is in there"
    )
}

/// Says of an account that comes without its spaces, or from a server that has
/// none, which of them are here all the same and are its again, whether from when it
/// left or because an earlier run of the move brought them; `None` if none are.
pub(super) fn as_it_was(
    store: &Store,
    account: &Account,
    from: &str,
) -> Result<Option<String>, String> {
    let did = &account.did;
    let few = Few::of(&all_here(store, account, &|space, here, _| {
        here.is_live() || (here.is_written() && space.authority().as_str() != did)
    })?);
    if few.all == 0 {
        return Ok(None);
    }
    let mut said = format!(
        "what is here of {few} is {did}'s again once the move is done. It is as it was when {did} \
         left, or when an earlier run brought it: what was changed or deleted at {from} since is \
         not known here"
    );
    let half = Few::of(&all_here(store, account, &|_, here, known| {
        is_half(here, known)
    })?);
    if half.all != 0 {
        said.push('\n');
        said.push_str(&of_half(&half, from, did));
    }
    Ok(Some(said))
}

/// Says of which spaces of the account's own nothing is here but what it wrote in
/// them, with the space itself elsewhere, or nowhere. All of them are named: an app
/// that makes one of that name has what is here of it deleted, and does not ask.
pub(crate) fn without_their_space(
    store: &Store,
    account: &Account,
    path: &str,
) -> Result<Option<String>, String> {
    let did = &account.did;
    let all = all_here(store, account, &|space, here, _| {
        !here.is_live() && here.is_written() && space.authority().as_str() == did
    })?;
    Ok((!all.is_empty()).then(|| {
        format!(
            "the space itself is not here, only what {did} wrote in it before, of each of these:\n  \
             {}\nA space made here anew under such a name begins empty, and what is here of it is \
             deleted then. Keep it first with\n  solarpds spaces export {} {did} <space> <file>",
            all.join("\n  "),
            typed(path)
        )
    }))
}

/// The account's spaces here of which `is` says yes to the space, to what is here of it
/// and to what is known of it.
fn all_here(
    store: &Store,
    account: &Account,
    is: &dyn Fn(SpaceRef<'_>, &Side, Option<&SameAt>) -> bool,
) -> Result<Vec<String>, String> {
    let mut all = Vec::new();
    store
        .spaces_here(account, &mut |space| all.push(space.to_owned()))
        .map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    for name in all {
        let space = space_of(&name)?;
        let (here, known) = Side::here(store, account, space)?;
        if is(space, &here, known.as_ref()) {
            found.push(name);
        }
    }
    Ok(found)
}

/// The fault of a repo that did not come to its end.
fn cut_short(failure: &solarpds_fetch::Error) -> Trouble {
    Trouble::This(format!("the repo did not come whole: {failure}"))
}

/// Whether what the store said is of the archive it was given, or of the store.
fn trouble(e: &SpaceError) -> Trouble {
    match e {
        SpaceError::Store(e) => Trouble::All(e.to_string()),
        other => Trouble::This(other.to_string()),
    }
}
