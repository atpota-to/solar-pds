//! Moving: a repo or a space taken in from another server, or given to one.
//!
//! None of these is answered yet.

use super::{Call, Caller, Given, Office};
use crate::respond::{Failure, Response, not_implemented};

/// Takes in a repo from an archive, in the place of what is there.
pub(super) fn import_repo(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Takes in what is said of a space, with its members.
pub(super) fn import_space_meta(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Gives what is said of a space, with its members.
pub(super) fn export_space_meta(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}
