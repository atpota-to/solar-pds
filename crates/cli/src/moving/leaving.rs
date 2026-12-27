//! What an account has in spaces, on its way out to the server it moves to: the
//! policy and the members of those that are its own, its repo in each, and the
//! blobs those name.
//!
//! All of it is sent while no writes to the account are taken here ([`Hold`]) and its
//! identity still names this server, and nothing here is changed by it. Where the account
//! has been before, that server may have something in the same spaces. What is to
//! be done with each is decided before anything is changed at either, by [`way`]:
//! what has been changed there since it was the same here is left, and where that
//! cannot be told, the account's owner is asked.
//!
//! Only once the account is active there does this server let go of its spaces.
//! What it keeps of its repos in them it knows to be the same there: when the
//! account comes home, what the other server has of them then is what became of
//! them.

use super::asked::{what_is_here, what_is_there};
use super::listed::{Head, each_space, head_there, settings_there, side_there};
use super::out::Hold;
use super::remote::{Failed, Remote, object};
use super::same::{Going, Side, Way, half_sent, same_now, way};
use super::{Few, recommended, space_of, taken_out, typed};
use crate::now_micros;
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc::State;
use solarpds_server::identity::{address, unended};
use solarpds_space::{Commit, star};
use solarpds_store::space::{
    ON_ITS_WAY, SameAt, Settings, SpaceError, SpaceHead, archive_whole, nothing_written,
};
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};

/// What an archive is sent as.
const ARCHIVE: &str = "application/vnd.dasl.star";

/// How many spaces, or blobs, are read from the store at a time. None of it is
/// read while something is being sent, which can take long.
const PAGE: usize = 100;

/// What an account has in spaces, being sent to another server.
pub(super) struct Leaving<'a> {
    /// The store it leaves.
    pub(super) store: &'a Store,
    /// The account, as it is here.
    pub(super) account: &'a Account,
    /// The server it moves to, with its session there.
    pub(super) new: &'a Remote,
    /// What the account's identity says there, or is to say, once that has been
    /// asked: see [`Leaving::its`].
    pub(super) its: OnceCell<State>,
    /// The spaces in which what is here is to take the place of what is there,
    /// whatever that is.
    pub(super) replace: &'a [String],
    /// The spaces that are to stay as they are, at both.
    pub(super) leave: &'a [String],
    /// What holds the account's writes back while this is sent.
    pub(super) hold: Option<&'a Hold<'a>>,
}

/// What is to be done with those of an account's spaces that are not simply sent.
#[derive(Debug, Default)]
pub(super) struct Looked {
    /// What was here when they were looked at, of every space.
    stood: Vec<(String, Side)>,
    /// Those of which nothing is sent.
    stay: BTreeSet<String>,
    /// Those in which the account has something there, and no repo here.
    empty: BTreeSet<String>,
    /// Those that the account has deleted here, and that are to be deleted there.
    pub(super) delete: BTreeSet<String>,
    /// Those of the account's own that are there.
    live: BTreeSet<String>,
    /// Those of the account's own that were let go of here, and of which something is to be
    /// sent all the same: the new server was put back to a copy from before it had that.
    left: Vec<String>,
    /// Whether what is here of any is not there.
    pub(super) lacks: bool,
    /// Those of the account's own that were let go of here and are not there either.
    pub(super) gone: Few,
}

/// How many spaces are told of at length when it is not clear what is to be done
/// with them. The others are only counted.
const TOLD: usize = 3;

/// What was sent.
#[derive(Debug, Default)]
pub(super) struct SentSpaces {
    /// How many spaces.
    pub(super) spaces: usize,
    /// How many blobs.
    pub(super) blobs: usize,
    /// At which revision of its own each of the account's own spaces was. The
    /// store has a bound for how many there can be.
    own: BTreeMap<String, Option<Tid>>,
}

/// How many spaces an account here is in, its own included.
pub(super) fn count(store: &Store, account: &Account) -> Result<usize, String> {
    let mut spaces = 0;
    store
        .spaces_of(account, None, None, None, &mut |_| {
            spaces += 1;
            true
        })
        .map_err(|e| e.to_string())?;
    Ok(spaces)
}

impl Leaving<'_> {
    /// Refuses to begin if the new server says to anybody that it is from before
    /// spaces. What else it says to whoever is not signed in tells nothing.
    pub(super) fn can_go(&self, spaces: usize) -> Result<(), String> {
        match self.ask() {
            Err(why) if why.no_such_method() => Err(self.too_old(spaces)),
            _ => Ok(()),
        }
    }

    /// Refuses to begin if the new server cannot take what the account has in
    /// spaces, or will not from this session. Nothing has been changed here by
    /// then; an account that was made there for the session stays there.
    pub(super) fn ready(&self, spaces: usize) -> Result<(), String> {
        match self.ask() {
            Ok(_) => Ok(()),
            Err(why) if why.no_such_method() => Err(self.too_old(spaces)),
            Err(why) => Err(format!(
                "{why}. {did} has {spaces} spaces here{as_it_was}. If the password is one made for \
                 an app, give the account's own, which may bring spaces in, {stay}",
                why = unended(&why.words),
                did = self.account.did,
                as_it_was = if self.is_active() {
                    ", and is as it was"
                } else {
                    ""
                },
                stay = self.or_stay()
            )),
        }
    }

    /// Asks the new server for the first of the account's spaces there, to see
    /// whether it has spaces at all.
    fn ask(&self) -> Result<Value, Failed> {
        self.new
            .get("com.atproto.space.listSpaces", &[("limit", "1")])
    }

    /// Whether the account is active here. One that an earlier run left
    /// deactivated is not as it was.
    fn is_active(&self) -> bool {
        matches!(self.store.account_status(self.account), Ok(None))
    }

    /// Says that the new server is from before spaces, and so cannot take any.
    fn too_old(&self, spaces: usize) -> String {
        let (did, to) = (&self.account.did, &self.new.base);
        format!(
            "{to} cannot take what {did} has in {spaces} spaces here: it is from before \
             spaces.{as_it_was} Move to a server that has them, {stay}",
            as_it_was = if self.is_active() {
                format!(" {did} is as it was.")
            } else {
                String::new()
            },
            stay = self.or_stay()
        )
    }

    /// Says how to move without spaces.
    fn or_stay(&self) -> String {
        format!(
            "or give --without-spaces to move without them: what is in them then stays here, where \
             nobody can read it once {} is active there",
            self.account.did
        )
    }

    /// What the new server would have the account's identity say, or what that says
    /// once it names that server.
    pub(super) fn its(&self) -> Result<&State, Failed> {
        if let Some(its) = self.its.get() {
            return Ok(its);
        }
        let its = recommended(self.new)?;
        Ok(self.its.get_or_init(|| its))
    }

    /// The new server's address as the identity is to name it, by which it is
    /// known when what is here was the same there.
    pub(super) fn server(&self) -> Result<String, Failed> {
        Ok(self.its()?.pds().map(address).unwrap_or_default())
    }

    /// Looks at what the new server has of the account's spaces, from a time that
    /// the account was there before, and decides what is to be done with each.
    /// Nothing has been changed by then. It is an error if the owner is to say
    /// what is to be done with one, and all that can be said of those has been
    /// said. `was_there` is whether the account was there before this run: of one
    /// that it made there is nothing but what the list names.
    pub(super) fn look(&self, was_there: bool) -> Result<Looked, String> {
        let (did, to) = (self.account.did.as_str(), self.new.base.as_str());
        let mut looked = Looked {
            stood: self.stands()?,
            ..Looked::default()
        };
        let mut here = self.here()?;
        // Put in one by one: collecting has them sorted, which takes 3 KiB of code.
        let mut unknown = BTreeSet::new();
        for space in self.replace.iter().chain(self.leave) {
            if !here.contains(space) {
                unknown.insert(space.clone());
            }
        }
        let some = !here.is_empty() || !unknown.is_empty();
        if !some && !was_there {
            return Ok(looked);
        }
        let mut asked = (Few::default(), Vec::new());
        let mut only_there = Few::default();
        let heard = each_space(self.new, did, self.leave, &mut |listed| {
            unknown.remove(&listed.space);
            let space = listed.space()?;
            let head = &listed.head;
            let is_here = here.remove(&listed.space)
                && self.decide(space, Some(head.clone()), &mut looked, &mut asked)?;
            let written = |(_, data)| data != nothing_written();
            if !is_here
                && (self.is_own(space) || head.clone().is_ok_and(|h| h.is_some_and(written)))
            {
                only_there.add(&listed.space);
            }
            Ok(())
        });
        // Whoever has nothing here has nothing to be asked about, and goes also to a
        // server that does not answer this.
        if some {
            heard?;
        }
        if only_there.all != 0 {
            println!(
                "{did} has something from before at {to} in {only_there} that is not here: it stays \
                 there as it is, and is {did}'s again once the move is done"
            );
        }
        if let Some(space) = unknown.first() {
            return Err(format!(
                "nothing is known of {space}, which was named to this command: {to} has no such \
                 space of {did}'s, and there is none here"
            ));
        }
        for name in &here {
            // A list may leave out what is there, so each is asked for by its name.
            if self.leave.contains(name) {
                if was_there && self.may_have(space_of(name)?) {
                    self.name_taken_out(space_of(name)?)?;
                }
                looked.stay.insert(name.clone());
            } else if was_there {
                self.decide(space_of(name)?, None, &mut looked, &mut asked)?;
            }
        }
        let (asked, told) = asked;
        if asked.all == 0 {
            return Ok(looked);
        }
        println!(
            "{} of {did}'s spaces have something at {to} and something else here, and it is not known \
             here which of the two is the later, or whether one has all that the other has:",
            asked.all
        );
        for told in told {
            println!("{told}");
        }
        Err(format!(
            "what is to be done with {asked} is to be said first. Nothing was changed at either \
             server{as_it_was}. --without-spaces moves without any of them",
            as_it_was = if self.is_active() {
                format!(", and {did} is as it was")
            } else {
                String::new()
            },
        ))
    }

    /// Whether what is here is still what was looked at. The account may have
    /// written something, or an app of its own have made a space, until the
    /// account was deactivated.
    pub(super) fn is_still(&self, looked: &Looked) -> Result<bool, String> {
        Ok(self.stands()? == looked.stood)
    }

    /// What there is here of every space, but for who else has written in it.
    fn stands(&self) -> Result<Vec<(String, Side)>, String> {
        let mut all = Vec::new();
        for space in self.here()? {
            let (side, _) = Side::here(self.store, self.account, space_of(&space)?)?;
            all.push((space, side));
        }
        Ok(all)
    }

    /// The names of the spaces of which there is anything here: see
    /// [`Store::spaces_here`].
    fn here(&self) -> Result<BTreeSet<String>, String> {
        let mut all = BTreeSet::new();
        self.store
            .spaces_here(self.account, &mut |space| {
                all.insert(space.to_owned());
            })
            .map_err(|e| e.to_string())?;
        Ok(all)
    }

    /// Whether a space is the account's own.
    fn is_own(&self, space: SpaceRef<'_>) -> bool {
        space.authority().as_str() == self.account.did
    }

    /// Decides on one space, of which `head` is what the list says of the account's
    /// repo, if it names the space. Those that the owner is to be asked about are
    /// counted in `asked`, with what is to be said of the first of them. Says whether
    /// there is anything of it here that could go there.
    fn decide(
        &self,
        space: SpaceRef<'_>,
        head: Option<Result<Option<Head>, String>>,
        looked: &mut Looked,
        (asked, told): &mut (Few, Vec<String>),
    ) -> Result<bool, String> {
        let to = &self.new.base;
        let (here, known) = Side::here(self.store, self.account, space)?;
        // Whether what the new server has is from before it had what is here, as after it was
        // put back to a copy, or a run that was sending it has not ended.
        let server = self.server()?;
        let is_due = |there: &Side| {
            known.as_ref().is_some_and(|known| {
                known.server == server && (known.here == ON_ITS_WAY || there.is_behind(known))
            })
        };
        // What is left here of a space that is not is not sent but for that.
        let is_left = here.settings == Settings::Not && (self.is_own(space) || here.repo.is_none());
        if is_left {
            if !here.is_written() {
                return Ok(false);
            }
            let there = side_there(self.new, space, &self.account.did, self.store, None);
            let Ok((there, _)) = there else {
                return Ok(false);
            };
            if !there.is_live() {
                looked.gone.add(space.as_str());
                return Ok(false);
            }
            if !is_due(&there) {
                return Ok(false);
            }
        }
        let name = space.as_str().to_owned();
        if self.leave.contains(&name) {
            println!(
                "{space} is left at {to}, as --leave-space asks; what is here of it stays as it is"
            );
            self.name_taken_out(space)?;
            looked.stay.insert(name);
            return Ok(true);
        }
        let deleted = here.settings == Settings::Deleted;
        let found = self.way(space, &here, known.as_ref(), head)?;
        if found.as_ref().is_ok_and(|(there, _)| there.is_live()) {
            looked.live.insert(name.clone());
        }
        let way = match &found {
            _ if self.replace.contains(&name) => Way::Ours,
            // It is the same but for the pictures, which may not have been there yet.
            Ok((_, Way::Theirs)) if is_left => Way::Ours,
            Ok((_, way)) => *way,
            Err(_) => Way::Ask,
        };
        match way {
            Way::Same | Way::Ours if deleted => {
                if found.map_or(true, |(there, _)| there.is_live()) {
                    looked.delete.insert(name);
                }
            }
            Way::Same | Way::Ours => {
                // One that is the same may lack its pictures, which come last.
                looked.lacks |=
                    way == Way::Ours || found.as_ref().is_ok_and(|(there, _)| is_due(there));
                if is_left {
                    looked.left.push(name.clone());
                }
                if here.repo.is_none() && found.map_or(true, |(there, _)| there.is_written()) {
                    looked.empty.insert(name);
                }
            }
            Way::Theirs => {
                println!(
                    "{space} is left as it is at {to}, which has another of it: nothing that {} has \
                     written in it here, or set for it, has not been there",
                    self.account.did
                );
                self.name_taken_out(space)?;
                looked.stay.insert(name);
            }
            Way::Ask => {
                asked.add(&name);
                if told.len() < TOLD {
                    let there = found.map(|(there, _)| there);
                    told.push(self.which(space, &here, there)?);
                }
            }
        }
        Ok(true)
    }

    /// Whether the new server has a space that is here, or does not say so.
    fn may_have(&self, space: SpaceRef<'_>) -> bool {
        side_there(self.new, space, &self.account.did, self.store, None)
            .map_or(true, |(there, _)| there.is_live())
    }

    /// Names whom the account took off a space's list here, where what the new server has of
    /// the space stays as it is. It names all of them: each is to be taken off there, and
    /// nothing else says who they are.
    fn name_taken_out(&self, space: SpaceRef<'_>) -> Result<(), String> {
        let out = taken_out(self.store, space)?;
        if self.is_own(space) && !out.is_empty() {
            println!(
                "whoever was taken off the list of those who write in {space} here may still be on \
                 the one at {}, and is to be taken off there as well then:",
                self.new.base
            );
            for did in out {
                println!("  {did}");
            }
        }
        Ok(())
    }

    /// What the new server has of a space, of which `head` is what the list says of
    /// the account's repo, and what is to be done with it, where `here` and `known`
    /// are what [`Side::here`] says of it. Or why that server does not say what it
    /// has, which is a fault of this space alone.
    fn way(
        &self,
        space: SpaceRef<'_>,
        here: &Side,
        known: Option<&SameAt>,
        head: Option<Result<Option<Head>, String>>,
    ) -> Result<Result<(Side, Way), String>, String> {
        let head = match head.transpose() {
            Ok(head) => head,
            Err(why) => return Ok(Err(why)),
        };
        let mut there = match side_there(self.new, space, &self.account.did, self.store, head) {
            Err(e) if e.status.is_some() => return Ok(Err(e.words)),
            there => there?.0,
        };
        let way = |there: &Side, server| way(Going::Out, here, there, known, server);
        let server = self.server()?;
        let found = way(&there, &server);
        // Each server writes some of the authority's own repo itself, so another
        // digest need not be that the account has written something else.
        let as_known = |all| {
            known
                .and_then(|known| known.there)
                .is_some_and(|(_, then)| then == all)
        };
        if let (true, Way::Ask | Way::Theirs, Some(repo)) =
            (self.is_own(space), found, &mut there.repo)
            && !as_known(repo.all)
        {
            match self.written_there(space) {
                Err(e) if e.status.is_some() => return Ok(Err(e.words)),
                written => repo.written = Some(written?),
            }
            let found = way(&there, &server);
            return Ok(Ok((there, found)));
        }
        Ok(Ok((there, found)))
    }

    /// The digest of what the account has written itself in a space of its own at
    /// the new server.
    fn written_there(&self, space: SpaceRef<'_>) -> Result<[u8; 32], Failed> {
        let query = [("space", space.as_str()), ("repo", &self.account.did)];
        let mut theirs = self.new.open("com.atproto.space.getRepo", &query)?;
        archive_whole(&mut theirs.body).map_err(|e| {
            let failure = theirs.body.failure();
            Failed::odd(failure.map_or_else(|| e.to_string(), |failure| failure.to_string()))
        })
    }

    /// Says what there is of a space at both servers, or why it is not known what
    /// is there, and how to have which.
    fn which(
        &self,
        space: SpaceRef<'_>,
        here: &Side,
        there: Result<Side, String>,
    ) -> Result<String, String> {
        let (did, to) = (&self.account.did, &self.new.base);
        let named = typed(space.as_str());
        let deleted = here.settings == Settings::Deleted;
        let ours = if deleted {
            format!("{did} has deleted it here")
        } else {
            what_is_here(self.store, self.account, space, here)?
        };
        let replace = if deleted {
            "have it deleted there too"
        } else if !here.is_written() && there.as_ref().is_ok_and(Side::is_written) {
            "have what is written there deleted, as nothing is here"
        } else {
            "have what is here take the place of what is there"
        };
        let theirs = match there {
            Err(why) => format!("what {to} has is not known: {}", unended(&why)),
            Ok(there) => what_is_there(to, did, here, &there),
        };
        Ok(format!(
            "{space}: {ours}; {theirs}. Give --replace-space {named} to {replace}, or --leave-space \
             {named} to leave both as they are: what is here of it then stays in this store, where \
             nobody is served it"
        ))
    }

    /// Sends all of it but what is to stay as it is there, and sees after each repo
    /// that the new server has what it was sent. From then on it is known to be the
    /// same there. The first that fails ends it.
    pub(super) fn send(&self, looked: &Looked) -> Result<SentSpaces, String> {
        let did = self.account.did.as_str();
        let mut sent = SentSpaces::default();
        let mut blobs = BTreeSet::new();
        let mut send = |space: SpaceRef<'_>| {
            if looked.stay.contains(space.as_str()) {
                return Ok(());
            }
            let failed = |why: String| {
                format!(
                    "what {did} has in {space} could not be brought to {}: {}. Run move-out \
                     again to try again, give --leave-space {} to leave that one here and take the \
                     others along, or give --without-spaces to move without any of its spaces",
                    self.new.base,
                    unended(&why),
                    typed(space.as_str())
                )
            };
            self.hold.map_or(Ok(()), Hold::goes_on)?;
            // As it was before it was sent: what is changed here meanwhile is not
            // there.
            let (here, known) = Side::here(self.store, self.account, space)?;
            let server = self.server().map_err(|e| failed(e.words))?;
            let keep = |same: &SameAt| {
                self.store
                    .space_same_keep(self.account, space, same)
                    .map_err(|e| match e {
                        SpaceError::Overtaken => "it has been changed here meanwhile".into(),
                        e => e.to_string(),
                    })
                    .map_err(failed)
            };
            // The answer may not come, or this stop part way. Until the repo has gone too, a
            // space of the account's own that was not there looks as if it had been emptied.
            let is_new = self.is_own(space) && !looked.live.contains(space.as_str());
            let is_known =
                known.is_some_and(|known| known.server == server && known.there.is_some());
            if is_known && !is_new {
                // Were what was changed here for it taken back then, what is here would look
                // as if it were there still.
                self.store
                    .space_same_going(self.account, space)
                    .map_err(|e| failed(e.to_string()))?;
            } else {
                keep(&half_sent(&here, &server))?;
            }
            // The space first: the new server writes some of the authority's
            // own repo in it from the policy and the members.
            let is_kept = self.is_own(space) && here.settings != Settings::Not;
            if is_kept {
                let rev = self.send_meta(space).map_err(failed)?;
                sent.own.insert(space.as_str().to_owned(), rev);
            }
            let empty = looked.empty.contains(space.as_str());
            let there = self.send_repo(space, empty).map_err(|why| {
                // The policy and the members are there, and lie over what is written there.
                failed(if is_kept && looked.live.contains(space.as_str()) {
                    format!(
                        "{}. The policy and the members that {} has of it are those from here by \
                         now, and what is written in it there may still be from before: whoever was \
                         let in here since can read that once {did} is active there",
                        unended(&why),
                        self.new.base
                    )
                } else {
                    why
                })
            })?;
            // Before the blobs, which may take long or fail: the next run sends those again. It
            // knows by the mark that they had not all gone.
            let there = Side::there(here.settings, there);
            let same = same_now(&here, &there, &server, true);
            keep(&same)?;
            self.store
                .space_same_going(self.account, space)
                .map_err(|e| failed(e.to_string()))?;
            sent.blobs += self.send_blobs(space, &mut blobs).map_err(failed)?;
            keep(&same)?;
            sent.spaces += 1;
            Ok(())
        };
        self.each(&mut send)?;
        for name in &looked.left {
            send(space_of(name)?)?;
        }
        Ok(sent)
    }

    /// Whether what is here of every space is what was sent, but for those that stay.
    pub(super) fn all_sent(&self, looked: &Looked) -> Result<bool, String> {
        let mut all = true;
        self.each(&mut |space| {
            if !looked.stay.contains(space.as_str()) {
                let (here, known) = Side::here(self.store, self.account, space)?;
                all &= self.went(&here, known.as_ref())?;
            }
            Ok(())
        })?;
        Ok(all)
    }

    /// Sends the policy, the members and the writers once more of the account's
    /// own spaces that others have written in since they were sent: this server
    /// is told of what they write until the identity names the other.
    pub(super) fn send_again(&self, sent: &SentSpaces) -> Result<(), String> {
        for (space, then) in &sent.own {
            let space = space_of(space)?;
            let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
            if hosted.is_some_and(|hosted| hosted.rev != *then) {
                self.send_meta(space)?;
            }
        }
        Ok(())
    }

    /// Says of which of its own spaces the policy and the members may be there from here
    /// and what is written in them from before, since a run that stopped had begun to
    /// send them and this move has left them. The two go in one after the other.
    pub(super) fn say_what_was_begun(&self) -> Result<(), String> {
        let mut begun = Few::default();
        for name in self.here()? {
            let space = space_of(&name)?;
            let known = self.store.space_same(self.account, space);
            if let Some(known) = known.map_err(|e| e.to_string())?
                && self.is_own(space)
                && known.here == ON_ITS_WAY
                && known.there.is_some()
                && known.server == self.server()?
            {
                begun.add(&name);
            }
        }
        if begun.all != 0 {
            println!(
                "an earlier run had begun to send {begun} to {to}, and this move leaves there what \
                 is there: that may be the policy and the members from here, and what was written \
                 there before. Whoever was let in here since can read that. Look with an app at who \
                 is in there",
                to = self.new.base
            );
        }
        Ok(())
    }

    /// The spaces of its own that the account has deleted here.
    pub(super) fn deleted(&self) -> Result<BTreeSet<String>, String> {
        let mut deleted = BTreeSet::new();
        for name in self.here()? {
            let settings = self.store.space_settings(self.account, space_of(&name)?);
            if settings.map_err(|e| e.to_string())? == Settings::Deleted {
                deleted.insert(name);
            }
        }
        Ok(deleted)
    }

    /// Lets go of the account's spaces here, now that it is active at the new
    /// server and its identity names that one: what others here write in them is
    /// told to it from now on. What is let go of here is gone, so that is done
    /// only with one that the new server has, and of which what is here is known
    /// to have been the same there. `let_go` names those that are to go whatever
    /// is known.
    ///
    /// `deleted` are those that the account had deleted here, and that were to be
    /// deleted there too when this run looked at them, before the account was
    /// active there. Without it, nobody knows by now whether one of them has been
    /// made again there, so they are only named.
    ///
    /// Gives those that are still here, but for those that were to stay.
    pub(super) fn let_go(
        &self,
        deleted: Option<&BTreeSet<String>>,
        let_go: &[String],
    ) -> Result<Few, String> {
        let mut few = Few::default();
        if !self.store.has_spaces().map_err(|e| e.to_string())? {
            return Ok(few);
        }
        let (did, to) = (self.account.did.as_str(), self.new.base.as_str());
        // Its own that are here, until it is known of each whether it can go.
        let mut here = BTreeSet::new();
        self.each(&mut |space| {
            if self.is_own(space) {
                here.insert(space.as_str().to_owned());
            }
            Ok(())
        })?;
        let mut keep = BTreeSet::new();
        let mut kept = |space: String, why: Option<String>| {
            if let_go.contains(&space) {
                return;
            }
            if !self.leave.contains(&space) {
                let Some(why) = why else { return };
                println!("{space} is not let go of here: {why}");
                few.add(&space);
            }
            keep.insert(space);
        };
        let deleted_here = self.deleted()?;
        let mut still = Vec::new();
        each_space(self.new, did, self.leave, &mut |listed| {
            if here.remove(&listed.space) {
                let lacks = if self.leave.contains(&listed.space) {
                    None
                } else {
                    self.lacks(listed.space()?, Some(listed.head.clone()))?
                };
                kept(listed.space.clone(), lacks);
            } else if deleted_here.contains(&listed.space) {
                still.push(listed.space.clone());
            }
            Ok(())
        })?;
        for space in still {
            if self.leave.contains(&space) {
                continue;
            }
            if !deleted.is_some_and(|deleted| deleted.contains(&space)) {
                println!(
                    "{space} was deleted here, and {to} has one of that name, from before or made \
                     there since: it is left. If it is to go, delete it there with an app"
                );
                continue;
            }
            let body = object(vec![("space", Value::Text(space.clone()))]);
            match self.new.post("com.atproto.space.deleteSpace", &body) {
                Ok(_) => println!("{space} was deleted here, and is deleted there too"),
                Err(e) => println!(
                    "{space} was deleted here, and {to} still has it from before: {}",
                    e.words
                ),
            }
        }
        for space in here {
            let named = space_of(&space)?;
            // A list may leave out what is there.
            let lacks = if self.leave.contains(&space) || let_go.contains(&space) {
                None
            } else {
                match settings_there(self.new, named, self.store).map(|(settings, _)| settings) {
                    Ok(Settings::Deleted) => Some(format!("{to} does not have it")),
                    Ok(_) => self.lacks(named, None)?,
                    Err(e) if e.status.is_some() => Some(e.words),
                    Err(e) => return Err(e.into()),
                }
            };
            kept(space, lacks);
        }
        self.store
            .spaces_left_but(self.account, &keep)
            .map_err(|e| e.to_string())?;
        Ok(few)
    }

    /// Why what is here of a space that is at the new server is not to go; `None` if
    /// it was the same there as it is here. It may have been changed there since.
    /// `head` is what the list says of the account's repo in it, if it names it.
    fn lacks(
        &self,
        space: SpaceRef<'_>,
        head: Option<Result<Option<Head>, String>>,
    ) -> Result<Option<String>, String> {
        let (did, to) = (&self.account.did, &self.new.base);
        let (here, known) = Side::here(self.store, self.account, space)?;
        if self.went(&here, known.as_ref())? {
            return Ok(None);
        }
        Ok(match self.way(space, &here, known.as_ref(), head)? {
            Ok((there, Way::Same)) => {
                // Nothing said so before now, as when this store was put back to a copy.
                let same = same_now(&here, &there, &self.server()?, true);
                self.store
                    .space_same_keep(self.account, space, &same)
                    .map_err(|e| e.to_string())?;
                None
            }
            Ok((_, Way::Theirs)) => None,
            Ok((there, _)) if there.repo.is_none() && here.is_written() => {
                Some(format!("{to} does not have {did}'s repo in it"))
            }
            Ok(_) => Some(format!(
                "{to} has something else of it, and it is not known that what is here was ever there"
            )),
            Err(why) => Some(why),
        })
    }

    /// Whether what is here of a space is as it was when it was the same at the new
    /// server.
    fn went(&self, here: &Side, known: Option<&SameAt>) -> Result<bool, String> {
        // One of which only the settings were sent has not been there.
        let whole = |known: &&SameAt| known.there.is_some() && here.is_as(known);
        let Some(known) = known.filter(whole) else {
            return Ok(false);
        };
        Ok(!known.server.is_empty() && known.server == self.server()?)
    }

    /// Where the account's repo in a space stands here, if there is one.
    fn head(&self, space: SpaceRef<'_>) -> Result<Option<SpaceHead>, String> {
        self.store
            .space_head(self.account, space)
            .map_err(|e| e.to_string())
    }

    /// Says once all is done what is left here of what the account had in spaces:
    /// a copy of it stays in the store at this path.
    pub(super) fn say_what_stays(&self, path: &str) -> Result<(), String> {
        let (did, to) = (self.account.did.as_str(), self.new.base.as_str());
        let (mut went, mut lacks) = (0, Few::default());
        for name in self.here()? {
            let space = space_of(&name)?;
            let (here, known) = Side::here(self.store, self.account, space)?;
            if !here.is_written() {
                continue;
            }
            if self.went(&here, known.as_ref())? {
                went += 1;
            } else {
                lacks.add(&name);
            }
        }
        if went + lacks.all != 0 {
            println!(
                "a copy of what {did} had in {} spaces stays in {path} and {path}.blobs. Nobody is \
                 served it. `solarpds delete-account` takes it away with the rest of the account, but \
                 for the copies made of those",
                went + lacks.all
            );
        }
        if went != 0 {
            println!(
                "if {did} comes home with move-in, what {to} has in those spaces by then takes its \
                 place"
            );
        }
        if lacks.all != 0 {
            println!(
                "what {did} has here in {lacks} is nowhere else as it is here, as far as this store \
                 knows: this run did not send it to {to}"
            );
        }
        Ok(())
    }

    /// Gives every space the account is in to `each`, a page read at a time.
    fn each(&self, each: &mut dyn FnMut(SpaceRef<'_>) -> Result<(), String>) -> Result<(), String> {
        let mut after: Option<String> = None;
        loop {
            let mut page = Vec::with_capacity(PAGE);
            self.store
                .spaces_of(self.account, None, None, after.as_deref(), &mut |space| {
                    page.push(space.to_owned());
                    page.len() < PAGE
                })
                .map_err(|e| e.to_string())?;
            for space in &page {
                each(space_of(space)?)?;
            }
            after = page.pop();
            if after.is_none() {
                return Ok(());
            }
        }
    }

    /// Sends a space's policy, members and writers; gives the revision it had.
    fn send_meta(&self, space: SpaceRef<'_>) -> Result<Option<Tid>, String> {
        let hosted = self
            .store
            .hosted_space(space)
            .map_err(|e| e.to_string())?
            .ok_or("it is not here any more")?;
        let mut file = self.store.scratch().map_err(|e| e.to_string())?;
        self.store
            .space_meta_export(&hosted, &mut file)
            .map_err(|e| e.to_string())?;
        self.send_file("com.atproto.space.importSpaceMeta", &mut file)?;
        Ok(hosted.rev)
    }

    /// Sends the account's repo in a space, if it has one, and sees that the new
    /// server has the same; gives where it stands there. Where the account has none
    /// here, one with nothing in it is sent if there is to be nothing there.
    fn send_repo(&self, space: SpaceRef<'_>, empty: bool) -> Result<Option<Head>, String> {
        let did = self.account.did.as_str();
        let mut file = self.store.scratch().map_err(|e| e.to_string())?;
        let ours = self
            .store
            .space_export_repo(self.account, space, &mut file)
            .map_err(|e| e.to_string())?;
        let ours = match ours {
            Some(ours) => (ours.rev, ours.data),
            None if empty => {
                let rev = Tid::from_parts(now_micros()?, 0).ok_or("the clock is not right")?;
                let nothing = Commit {
                    repo: Did::new(did).map_err(|e| e.to_string())?,
                    space,
                    rev,
                    data: nothing_written(),
                };
                let mut archive = Vec::new();
                star::head(&nothing.star_meta(), &mut archive);
                star::end(&mut archive);
                file.write_all(&archive).map_err(|e| e.to_string())?;
                (rev, nothing.data)
            }
            None => return Ok(None),
        };
        self.send_file("com.atproto.space.importRepo", &mut file)?;

        let Some((rev, data)) = head_there(self.new, space.as_str(), did)? else {
            // Some servers say so of a repo with nothing in it.
            if ours.1 == nothing_written() {
                return Ok(None);
            }
            return Err("it says that it took the repo, and then that it has none".into());
        };
        // Whoever follows the repo has seen this server's revisions, and takes a
        // lower one for something it knows already.
        if rev < ours.0 {
            return Err(format!(
                "it has the repo at revision {rev}, which is before {}, where it is here: its clock \
                 may be slow",
                ours.0
            ));
        }
        if data == ours.1 || self.same_but_for_settings(space, &mut file)? {
            return Ok(Some((rev, data)));
        }
        Err("what it has of the repo is not what it was sent".into())
    }

    /// Whether the new server's repo in one of the account's own spaces differs
    /// from the archive it was sent only in the records that each server writes
    /// from the policy and the members itself.
    fn same_but_for_settings(&self, space: SpaceRef<'_>, ours: &mut File) -> Result<bool, String> {
        if !self.is_own(space) {
            return Ok(false);
        }
        ours.rewind().map_err(|e| e.to_string())?;
        let ours = archive_whole(ours).map_err(|e| e.to_string())?;
        Ok(ours == self.written_there(space)?)
    }

    /// Sends the blobs the account's records in a space name, but for those in
    /// `sent`, which other spaces name too; returns how many. The new server is
    /// not asked what it is missing: its list of that is of the public repo.
    fn send_blobs(&self, space: SpaceRef<'_>, sent: &mut BTreeSet<Cid>) -> Result<usize, String> {
        let Some(head) = self.head(space)? else {
            return Ok(0);
        };
        let (mut blobs, mut after) = (0, None);
        loop {
            let mut page = Vec::with_capacity(PAGE);
            self.store
                .space_blobs(&head, after.as_ref(), &mut |cid| {
                    page.push(*cid);
                    page.len() < PAGE
                })
                .map_err(|e| e.to_string())?;
            for cid in &page {
                if sent.contains(cid) {
                    continue;
                }
                self.hold.map_or(Ok(()), Hold::goes_on)?;
                let blob = self
                    .store
                    .space_blob(&head, cid)
                    .map_err(|e| e.to_string())?;
                let Some(blob) = blob else {
                    println!("blob {cid} is not here either; it stays missing");
                    continue;
                };
                let mut file =
                    File::open(&blob.path).map_err(|e| format!("{}: {e}", blob.path.display()))?;
                let taken = self.new.send_file(
                    "com.atproto.repo.uploadBlob",
                    &blob.mime,
                    &mut file,
                    blob.size,
                )?;
                let link = taken.get("blob").and_then(|blob| blob.get("ref"));
                if !matches!(link, Some(Value::Link(link)) if link == cid.as_bytes().as_slice()) {
                    return Err(format!("it took blob {cid} for another"));
                }
                sent.insert(*cid);
                blobs += 1;
            }
            after = page.pop();
            if after.is_none() {
                return Ok(blobs);
            }
        }
    }

    /// Sends a file from its beginning.
    fn send_file(&self, nsid: &str, file: &mut File) -> Result<Value, Failed> {
        let length = file
            .seek(SeekFrom::End(0))
            .and_then(|length| file.rewind().map(|()| length))
            .map_err(|e| Failed::unanswered(format!("the archive could not be read back: {e}")))?;
        self.new.send_file(nsid, ARCHIVE, file, length)
    }
}
