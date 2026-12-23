//! Reading a repo in a space: by the account whose it is, or by anyone the
//! space's authority has given a credential.
//!
//! What came with a credential is checked here, before anything is said of
//! whether the account has a repo in that space at all.
//!
//! None of these is answered yet.

use super::{Call, Caller, Given, Office};
use crate::respond::{Failure, Response, not_implemented};

/// One record.
pub(super) fn get_record(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// The records, a page at a time.
pub(super) fn list_records(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// What the repo is at, signed if a MAC is asked for.
pub(super) fn get_latest_commit(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// What has changed since a revision, a page at a time.
pub(super) fn list_repo_ops(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// All of it, as a STAR archive. A large one is made in a file, once
/// [`Office::long`] has said that there is a place for it.
pub(super) fn get_repo(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// The names of its blobs, a page at a time.
pub(super) fn list_blobs(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// One blob. It is sent as [`Body::File`](crate::respond::Body::File), whose
/// file is known to be there before the answer begins.
pub(super) fn get_blob(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// The spaces the account has a repo in, or keeps.
pub(super) fn list_spaces(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// A token with which an app asks a space's authority for a credential in the
/// account's name.
pub(super) fn get_delegation_token(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}
