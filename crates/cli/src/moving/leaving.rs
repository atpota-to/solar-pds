//! What an account has in spaces, on its way out to the server it moves to: the
//! policy and the members of those that are its own, its repo in each, and the
//! blobs those name.
//!
//! All of it is sent while the account is deactivated here and its identity
//! still names this server, and nothing here is changed by it. Only once the
//! account is active there does this server let go of its spaces, and keep of
//! its repos in them that they went along: when it comes home, what the other
//! server has of them then is what became of them.

use super::listed::{Head, each_space, head_there};
use super::remote::{Failed, Remote, object};
use super::{NAMED, a_few, unended};
use solarpds_drisl::{Cid, Value};
use solarpds_store::space::{SpaceHead, archive_whole};
use solarpds_store::{Account, Store};
use solarpds_syntax::{SpaceRef, Tid};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Seek, SeekFrom};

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
}

/// What came of letting go of an account's spaces.
#[derive(Debug, Default)]
pub(super) struct LetGo {
    /// How many are still here, since the new server does not have them.
    pub(super) kept: usize,
    /// The first of those.
    pub(super) named: Vec<String>,
}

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

    /// Sends all of it, and sees after each repo that the new server has what it
    /// was sent. The first that fails ends it.
    pub(super) fn send(&self) -> Result<SentSpaces, String> {
        let did = self.account.did.as_str();
        let mut sent = SentSpaces::default();
        let mut blobs = BTreeSet::new();
        self.each(&mut |space| {
            let failed = |why: String| {
                format!(
                    "what {did} has in {space} could not be brought to {}: {}. Run move-out \
                     again to try again, or give --without-spaces to move without any of its \
                     spaces",
                    self.new.base,
                    unended(&why)
                )
            };
            // The space first: the new server writes some of the authority's
            // own repo in it from the policy and the members.
            if space.authority().as_str() == did {
                let rev = self.send_meta(space).map_err(failed)?;
                sent.own.insert(space.as_str().to_owned(), rev);
            }
            self.send_repo(space).map_err(failed)?;
            sent.blobs += self.send_blobs(space, &mut blobs).map_err(failed)?;
            sent.spaces += 1;
            Ok(())
        })?;
        Ok(sent)
    }

    /// Sends the policy, the members and the writers once more of the account's
    /// own spaces that others have written in since they were sent: this server
    /// is told of what they write until the identity names the other.
    pub(super) fn send_again(&self, sent: &SentSpaces) -> Result<(), String> {
        for (space, then) in &sent.own {
            let space = SpaceRef::new(space).map_err(|e| e.to_string())?;
            let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
            if hosted.is_some_and(|hosted| hosted.rev != *then) {
                self.send_meta(space)?;
            }
        }
        Ok(())
    }

    /// Which of the spaces that the account has deleted here the new server has,
    /// from a time the account was there before. To be asked before the identity
    /// names that server: from then on the account can make another there of the
    /// same name.
    pub(super) fn deleted_here(&self) -> Result<BTreeSet<String>, String> {
        let (deleted, mut there) = (self.deleted()?, BTreeSet::new());
        if !deleted.is_empty() {
            let did = self.account.did.as_str();
            each_space(self.new, did, &[], &mut |listed| {
                if deleted.contains(&listed.space) {
                    there.insert(listed.space.clone());
                }
                Ok(())
            })?;
        }
        Ok(there)
    }

    /// Lets go of the account's spaces here, now that it is active at the new
    /// server and its identity names that one: what others here write in them is
    /// told to it from now on. Not of one that the new server does not say it has,
    /// with all that the account wrote in it here: what is let go of here is gone.
    /// `let_go` names those that are to go whatever it says.
    ///
    /// `deleted` are those that the account had deleted here, and which the new
    /// server had all the same before the account was active there: they are
    /// deleted there too. Without it, nobody knows by now whether one of them has
    /// been made again there, so they are only named.
    ///
    /// Once none is left, it is kept of the account's repos that they went along.
    pub(super) fn let_go(
        &self,
        deleted: Option<&BTreeSet<String>>,
        let_go: &[String],
    ) -> Result<LetGo, String> {
        let mut done = LetGo::default();
        if !self.store.has_spaces().map_err(|e| e.to_string())? {
            return Ok(done);
        }
        let (did, to) = (self.account.did.as_str(), self.new.base.as_str());
        let mut here = BTreeMap::new();
        self.each(&mut |space| {
            if space.authority().as_str() == did {
                here.insert(space.as_str().to_owned(), format!("{to} does not have it"));
            }
            Ok(())
        })?;
        let deleted_here = self.deleted()?;
        let (mut still, mut went) = (Vec::new(), Vec::new());
        each_space(self.new, did, &[], &mut |listed| {
            let space = listed.space()?;
            if let Some(why) = here.get_mut(&listed.space) {
                match self.has(space, &listed.head)? {
                    None => _ = here.remove(&listed.space),
                    Some(lacks) => *why = lacks,
                }
            } else if deleted_here.contains(&listed.space) {
                still.push(listed.space.clone());
            } else if !listed.is_of(did)
                && self.head(space)?.is_some()
                && self.has(space, &listed.head)?.is_none()
            {
                went.push(listed.space.clone());
            }
            Ok(())
        })?;
        for space in still {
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
        let mut keep = BTreeSet::new();
        for (space, why) in here {
            if let_go.contains(&space) {
                continue;
            }
            println!("{space} is not let go of here: {why}");
            done.kept += 1;
            if done.named.len() < NAMED {
                done.named.push(space.clone());
            }
            keep.insert(space);
        }
        self.store
            .spaces_left_but(self.account, &keep)
            .map_err(|e| e.to_string())?;
        if keep.is_empty() {
            self.store
                .spaces_went(self.account, &went)
                .map_err(|e| e.to_string())?;
        }
        Ok(done)
    }

    /// What the new server lacks of a space that it lists, where the account's
    /// repo in it is as `there`; `None` if it has all that the account wrote here.
    /// It may have been written to there since, but not have gone back.
    fn has(
        &self,
        space: SpaceRef<'_>,
        there: &Result<Option<Head>, String>,
    ) -> Result<Option<String>, String> {
        let Some(head) = self.head(space)? else {
            return Ok(None);
        };
        if !self.store.space_written(&head).map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let (did, to) = (&self.account.did, &self.new.base);
        Ok(match there {
            Ok(Some((rev, _))) if *rev >= head.rev => None,
            Ok(Some((rev, _))) => Some(format!(
                "{to} has {did}'s repo in it at revision {rev}, which is before {}, where it is here",
                head.rev
            )),
            Ok(None) => Some(format!("{to} does not have {did}'s repo in it")),
            Err(why) => Some(why.clone()),
        })
    }

    /// Where the account's repo in a space stands here, if there is one.
    fn head(&self, space: SpaceRef<'_>) -> Result<Option<SpaceHead>, String> {
        self.store
            .space_head(self.account, space)
            .map_err(|e| e.to_string())
    }

    /// The spaces of its own that the account has deleted here.
    fn deleted(&self) -> Result<BTreeSet<String>, String> {
        let mut deleted = BTreeSet::new();
        self.store
            .spaces_deleted(self.account, &mut |space| {
                deleted.insert(space.to_owned());
            })
            .map_err(|e| e.to_string())?;
        Ok(deleted)
    }

    /// Says once all is done what is left here of what the account had in spaces:
    /// a copy of it stays in the store at this path.
    pub(super) fn say_what_stays(&self, path: &str) -> Result<(), String> {
        let (did, to) = (self.account.did.as_str(), self.new.base.as_str());
        let mut all = BTreeSet::new();
        self.store
            .spaces_with_source(self.account, &mut |space| {
                all.insert(space.to_owned());
            })
            .map_err(|e| e.to_string())?;
        self.each(&mut |space| {
            all.insert(space.as_str().to_owned());
            Ok(())
        })?;
        let (mut went, mut lacks) = (0, Vec::new());
        for space in all {
            let named = SpaceRef::new(&space).map_err(|e| e.to_string())?;
            let Some(head) = self.head(named)? else {
                continue;
            };
            if !self.store.space_written(&head).map_err(|e| e.to_string())? {
                continue;
            }
            let source = self.store.space_source(&head).map_err(|e| e.to_string())?;
            if source.is_some() {
                went += 1;
            } else {
                lacks.push(space);
            }
        }
        if went + lacks.len() != 0 {
            println!(
                "a copy of what {did} had in {} spaces stays in {path} and {path}.blobs. Nobody is \
                 served it, and no command removes it: it goes only with those and with every copy \
                 made of them",
                went + lacks.len()
            );
        }
        if went != 0 {
            println!(
                "if {did} comes home with move-in, what {to} has in those spaces by then takes its \
                 place"
            );
        }
        if !lacks.is_empty() {
            println!(
                "what {did} has here in {} is nowhere else as it is here: {to} has nothing of it, or \
                 something older",
                a_few(&lacks, lacks.len())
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
                each(SpaceRef::new(space).map_err(|e| e.to_string())?)?;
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
    /// server has the same.
    fn send_repo(&self, space: SpaceRef<'_>) -> Result<(), String> {
        let did = self.account.did.as_str();
        let mut file = self.store.scratch().map_err(|e| e.to_string())?;
        let Some(ours) = self
            .store
            .space_export_repo(self.account, space, &mut file)
            .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        self.send_file("com.atproto.space.importRepo", &mut file)?;

        let Some((rev, data)) = head_there(self.new, space.as_str(), did)? else {
            return Err("it says that it took the repo, and then that it has none".into());
        };
        // Whoever follows the repo has seen this server's revisions, and takes a
        // lower one for something it knows already.
        if rev < ours.rev {
            return Err(format!(
                "it has the repo at revision {rev}, which is before {}, where it is here: its clock \
                 may be slow",
                ours.rev
            ));
        }
        if data == ours.data || self.same_but_for_settings(space, &mut file)? {
            return Ok(());
        }
        Err("what it has of the repo is not what it was sent".into())
    }

    /// Whether the new server's repo in one of the account's own spaces differs
    /// from the archive it was sent only in the records that each server writes
    /// from the policy and the members itself.
    fn same_but_for_settings(&self, space: SpaceRef<'_>, ours: &mut File) -> Result<bool, String> {
        let did = self.account.did.as_str();
        if space.authority().as_str() != did {
            return Ok(false);
        }
        ours.rewind().map_err(|e| e.to_string())?;
        let ours = archive_whole(ours).map_err(|e| e.to_string())?;
        let mut theirs = self.new.open(
            "com.atproto.space.getRepo",
            &[("space", space.as_str()), ("repo", did)],
        )?;
        let theirs = archive_whole(&mut theirs.body).map_err(|e| e.to_string())?;
        Ok(ours == theirs)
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
            .map_err(|e| Failed {
                status: None,
                error: None,
                words: format!("the archive could not be read back: {e}"),
            })?;
        self.new.send_file(nsid, ARCHIVE, file, length)
    }
}
