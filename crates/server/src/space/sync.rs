//! Letting readers in: whoever keeps a copy of a space shows its authority
//! that someone in it has sent them, and is given a credential that every
//! server with a repo of the space takes.
//!
//! None of these is answered yet.

use super::{Call, Caller, Given, Office};
use crate::respond::{Failure, Response, not_implemented};

/// Gives a credential, to anyone whose delegation token is good. Asked while
/// writes are closed too: then nobody new is put on the list of those who are
/// told of changes, and is told to come back.
pub(super) fn authorize_space_sync(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Whose repos the space is made of, a page at a time.
pub(super) fn list_writers(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}
