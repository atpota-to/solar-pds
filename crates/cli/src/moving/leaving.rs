//! What an account has in spaces, on its way out to the server it moves to: the
//! policy and the members of those that are its own, its repo in each, and the
//! blobs those name.
//!
//! All of it is sent while the account is deactivated here and its identity
//! still names this server, and nothing here is changed by it. Only once the
//! account is active there does this server let go of its spaces, and keep of
//! its repos in them that they went along: when it comes home, what the other
//! server has of them then is what became of them.

use super::listed::{each_space, head_there};
use super::remote::{Failed, Remote, object};
use super::unended;
use solarpds_drisl::{Cid, Value};
use solarpds_store::space::archive_whole;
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
    /// Refuses to begin if the new server cannot take what the account has in
    /// spaces, or will not from this session. Nothing has been changed by then.
    pub(super) fn ready(&self, spaces: usize) -> Result<(), String> {
        let (did, to) = (self.account.did.as_str(), self.new.base.as_str());
        let stay = format!(
            "or give --without-spaces to move without them: what is in them then stays here, where \
             nobody can read it once {did} is active there"
        );
        let why = match self
            .new
            .get("com.atproto.space.listSpaces", &[("limit", "1")])
        {
            Ok(_) => return Ok(()),
            Err(e) => e,
        };
        Err(if why.no_such_method() {
            format!(
                "{to} cannot take what {did} has in {spaces} spaces here: it is from before spaces. \
                 {did} is as it was. Move to a server that has them, {stay}"
            )
        } else {
            format!(
                "{why}. {did} has {spaces} spaces here, and is as it was. If the password is one \
                 made for an app, give the account's own, which may bring spaces in, {stay}",
                why = unended(&why.words)
            )
        })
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

    /// Lets go of the account's spaces here, now that it is active at the new
    /// server and its identity names that one: what others here write in them is
    /// told to it from now on. Not before the new server says that it has each of
    /// them, since what is let go of here is gone.
    ///
    /// One that the account deleted here, and which the new server still has from
    /// a time the account was there before, is deleted there too. Of the account's
    /// repos in all of them it is kept that they went along.
    pub(super) fn let_go(&self) -> Result<(), String> {
        if !self.store.has_spaces().map_err(|e| e.to_string())? {
            return Ok(());
        }
        let did = self.account.did.as_str();
        let mut here = BTreeSet::new();
        self.each(&mut |space| {
            if space.authority().as_str() == did {
                here.insert(space.as_str().to_owned());
            }
            Ok(())
        })?;
        let (mut deleted, mut went) = (BTreeSet::new(), Vec::new());
        each_space(self.new, did, &[], &mut |listed| {
            if !listed.is_of(did) {
                let ours = self
                    .store
                    .space_head(self.account, listed.space()?)
                    .map_err(|e| e.to_string())?;
                if let (Some(ours), Ok(Some((rev, _)))) = (ours, &listed.head)
                    && *rev >= ours.rev
                {
                    went.push(listed.space.clone());
                }
            } else if !here.remove(&listed.space) && self.is_deleted(listed.space()?)? {
                deleted.insert(listed.space.clone());
            }
            Ok(())
        })?;
        if let Some(space) = here.first() {
            return Err(format!(
                "{} does not have {space}, and so what is here of {did}'s own spaces stays here",
                self.new.base
            ));
        }
        for space in deleted {
            let body = object(vec![("space", Value::Text(space.clone()))]);
            match self.new.post("com.atproto.space.deleteSpace", &body) {
                Ok(_) => println!("{space} was deleted here, and is deleted there too"),
                Err(e) => println!(
                    "{space} was deleted here, and {} still has it from before: {}",
                    self.new.base, e.words
                ),
            }
        }
        self.store
            .spaces_left(self.account)
            .map_err(|e| e.to_string())?;
        self.store
            .spaces_went(self.account, &went)
            .map_err(|e| e.to_string())
    }

    /// Whether a space of the account's own was here and it has deleted it.
    fn is_deleted(&self, space: SpaceRef<'_>) -> Result<bool, String> {
        let hosted = self.store.hosted_space(space).map_err(|e| e.to_string())?;
        Ok(hosted.is_some_and(|hosted| hosted.policy().is_none()))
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
        let head = self
            .store
            .space_head(self.account, space)
            .map_err(|e| e.to_string())?;
        let Some(head) = head else {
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
