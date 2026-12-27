//! Reading the whole of a repo in a space, as a STAR archive.
//!
//! A small one is put together in memory with the store in hand, which takes
//! a moment. A large one would take a while, and a repo whose owner is about
//! changes all the time: sent as it is read, it would be cut off at every
//! change and never arrive. So it is read at one moment over a connection of
//! its own, in this request's thread, while everyone else goes on with the
//! store, and into a file that has no name. That is sent afterwards, however
//! slowly it is taken, and holds up nothing but the place it has among the
//! long answers.
//!
//! Each such file is written to the disk, and in a space that anybody may read
//! anybody may ask for it. So there is one of a repo at a revision for all who
//! read it at the time, there is none for a question that wants only the head,
//! and what one network may have made in an hour has an end: see [`Archives`].

use super::caller::Reader;
use super::mac::mac;
use super::memory::{Written, network};
use super::reads::{Named, commit_of, let_read, never_written};
use super::{Call, Caller, Given, Office};
use crate::oauth::hold;
use crate::respond::{Body, Failure, Response, with};
use solarpds_space::Profile;
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, SpaceRef};
use std::fs::File;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, Weak};

/// What an archive says it is.
const STAR: &str = "application/vnd.dasl.star";

/// The most bytes of records that an archive put together in memory has.
const IN_MEMORY: u64 = 1024 * 1024;

/// The large archives that are being sent, and how much was written for whom.
///
/// The place of an archive is held on to while the archive is made, and the store
/// is taken for a moment meanwhile. So nobody asks for one with the store in hand.
pub(super) struct Archives {
    /// Those there are, each for as long as someone reads it. One whose file is
    /// gone goes when the next is asked for.
    there: Mutex<Vec<Arc<Shared>>>,
    /// How much each network had written lately, but for what the accounts
    /// here had their own apps read.
    written: Mutex<Written>,
}

/// The place of one archive, for all who read it at the time.
struct Shared {
    /// Which repo it is of and at which revision, as the header a MAC is over
    /// says it.
    of: String,
    /// The archive. It is held on to while that is made, so that whoever else
    /// asks for it then waits for it and does not make another.
    made: Mutex<Option<(Weak<File>, u64, String)>>,
}

/// An archive in a file: that, how long it is, and what a MAC over it covers.
type Made = (Arc<File>, u64, String);

impl Archives {
    /// None.
    pub(super) const fn new() -> Archives {
        Archives {
            there: Mutex::new(Vec::new()),
            written: Mutex::new(Written::new()),
        }
    }

    /// The archive `of` a repo at a revision: the one that others are reading,
    /// or else what `make` makes, which is a file and what came of writing the
    /// archive to it.
    ///
    /// `network` is where whoever asks is, by the name it is counted under. If
    /// it has had as much written lately as it may, none is made for it. One
    /// that is there already costs nothing, and anybody has it. There is no
    /// network for an account's own app, and nothing is counted for it: a move is
    /// one, and reads all that the account has, however much that is.
    fn get(
        &self,
        of: String,
        network: Option<u64>,
        now_ms: u64,
        make: impl FnOnce() -> Result<(File, Result<(u64, String), Failure>), Failure>,
    ) -> Result<Made, Failure> {
        let shared = self.place(of);
        let mut made = hold(&shared.made);
        if let Some((file, length, covered)) = &*made
            && let Some(file) = file.upgrade()
        {
            return Ok((file, *length, covered.clone()));
        }
        if let Some(network) = network
            && let Some(wait) = hold(&self.written).wait(network, now_ms)
        {
            return Err(too_much(wait));
        }
        let (file, done) = make()?;
        if let Some(network) = network {
            // Also if there was no room for all of it: what is there is written.
            let bytes = file.metadata().map_or(0, |file| file.len());
            hold(&self.written).count(network, bytes, now_ms);
        }
        let (length, covered) = done?;
        let file = Arc::new(file);
        *made = Some((Arc::downgrade(&file), length, covered.clone()));
        Ok((file, length, covered))
    }

    /// The place of the archive `of` a repo at a revision.
    fn place(&self, of: String) -> Arc<Shared> {
        let mut there = hold(&self.there);
        // Nobody has a place that is only in this list, so nobody is waited for
        // here: it is given out by nothing but this.
        there.retain(|one| {
            Arc::strong_count(one) > 1
                || matches!(&*hold(&one.made), Some((file, ..)) if file.strong_count() > 0)
        });
        if let Some(one) = there.iter().find(|one| one.of == of) {
            return one.clone();
        }
        let one = Arc::new(Shared {
            of,
            made: Mutex::new(None),
        });
        there.push(one.clone());
        one
    }
}

/// The refusal of a large archive to a network that has had as much written as
/// it may, until this many seconds from now.
fn too_much(wait: u64) -> Failure {
    Failure::new(
        429,
        "RateLimitExceeded",
        "too many large repos have been asked for whole from where you are: try again later, or \
         read what is new with listRepoOps",
    )
    .after(wait)
}

/// All of it, as a STAR archive. A large one is made in a file, once
/// [`Office::long`] has said that there is a place for it.
pub(super) fn get_repo(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let asked = Named::of(&params)?;
    let (space, repo) = asked.both()?;

    let reader = let_read(office, call, caller, space, repo)?;
    let mac = mac(office, call, &reader, Profile::Commit)?;
    let whose = (reader.account(), repo);

    let app = office.app();
    let (small, of) = app.store().snapshot(|store| {
        let head = store
            .space_head(whose.0, space)?
            .ok_or_else(|| never_written(space))?;
        let commit = commit_of(space, repo, &head);
        if store.space_size(&head, IN_MEMORY)?.bytes > IN_MEMORY {
            return Ok((None, commit.header()));
        }
        let mut bytes = Vec::new();
        store.space_archive(&head, &commit.star_meta(), &mut bytes)?;
        Ok::<_, Failure>((Some(bytes), commit.header()))
    })?;
    let mut response = with(200, STAR, Vec::new());
    let covered = match small {
        Some(bytes) => {
            drop(app);
            response.body = Body::Bytes(bytes);
            of
        }
        None => {
            office.long(&app)?;
            drop(app);
            let (body, covered) = large(office, call, &reader, whose, space, of)?;
            response.body = body;
            covered
        }
    };
    if let Some(mac) = mac {
        mac.sign(&mut response, covered);
    }
    Ok(response)
}

/// A large archive, and what a MAC over it covers. `of` is what that was when
/// the repo was looked at. For a question that wants the head alone it is only
/// counted how long it would be.
fn large(
    office: Office<'_>,
    call: &Call,
    reader: &Reader<'_>,
    whose: (&Account, Did<'_>),
    space: SpaceRef<'_>,
    of: String,
) -> Result<(Body, String), Failure> {
    let own = || office.app().store().another();
    if call.head_only {
        let (length, covered) = write_out(&own()?, whose, space, &mut io::sink())?;
        return Ok((Body::Length(length), covered));
    }
    let network = match reader {
        Reader::Account(_) => None,
        Reader::Syncer(_) => Some(network(call.from)),
    };
    let memory = office.memory;
    let archives = &memory.spaces.archives;
    let (file, length, covered) = archives.get(of, network, memory.now_ms(), || {
        let own = own()?;
        let mut file = own.scratch()?;
        let done = write_out(&own, whose, space, &mut file);
        Ok((file, done))
    })?;
    Ok((Body::File(file, length), covered))
}

/// Writes a repo as it stands at one moment as an archive. Says how long it
/// came to be, and what a MAC over it covers.
///
/// It may have been written to since it was found to be large, or emptied: it
/// is what it is now that is written.
fn write_out(
    own: &Store,
    (account, repo): (&Account, Did<'_>),
    space: SpaceRef<'_>,
    out: &mut dyn Write,
) -> Result<(u64, String), Failure> {
    own.snapshot(|store| {
        let head = store
            .space_head(account, space)?
            .ok_or_else(|| never_written(space))?;
        let commit = commit_of(space, repo, &head);
        let length = store.space_archive(&head, &commit.star_meta(), out)?;
        Ok((length, commit.header()))
    })
}

#[cfg(test)]
#[path = "whole_tests.rs"]
mod tests;
