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

use super::mac::mac;
use super::reads::{Named, commit_of, let_read, never_written};
use super::{Call, Caller, Given, Office};
use crate::respond::{Body, Failure, Response, internal, with};
use solarpds_space::Profile;
use solarpds_store::{Account, Store};
use solarpds_syntax::{Did, SpaceRef};
use std::fs::File;
use std::io::{Seek, Write};

/// What an archive says it is.
const STAR: &str = "application/vnd.dasl.star";

/// The most bytes of records that an archive put together in memory has.
const IN_MEMORY: u64 = 1024 * 1024;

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
    let small = app.store().snapshot(|store| {
        let head = store
            .space_head(whose.0, space)?
            .ok_or_else(|| never_written(space))?;
        if store.space_size(&head, IN_MEMORY)?.bytes > IN_MEMORY {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        let commit = commit_of(space, repo, &head);
        store.space_archive(&head, &commit.star_meta(), &mut bytes)?;
        Ok::<_, Failure>(Some((bytes, commit.header())))
    })?;
    let (mut response, covered) = match small {
        Some((bytes, covered)) => {
            drop(app);
            (with(200, STAR, bytes), covered)
        }
        None => {
            office.long(&app)?;
            let own = app.store().another()?;
            drop(app);
            let mut file = own.scratch_file()?;
            let (length, covered) = write_out(&own, whose, space, &mut file)?;
            file.rewind()
                .map_err(|e| internal(format_args!("going back to an archive's start: {e}")))?;
            (sent_from(file, length), covered)
        }
    };
    if let Some(mac) = mac {
        mac.sign(&mut response, covered);
    }
    Ok(response)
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

/// The answer that an archive in a file is.
fn sent_from(file: File, length: u64) -> Response {
    let mut response = with(200, STAR, Vec::new());
    response.body = Body::File(file, length);
    response
}

#[cfg(test)]
#[path = "whole_tests.rs"]
mod tests;
