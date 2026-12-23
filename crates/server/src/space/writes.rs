//! Writing to a repo in a space: an account here changes what it has there.
//!
//! None of these is answered yet.

use super::{Call, Caller, Given, Office};
use crate::respond::{Failure, Response, not_implemented};

/// Writes a new record.
pub(super) fn create_record(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Writes a record, in the place of the one that is there if there is one.
pub(super) fn put_record(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Takes a record out.
pub(super) fn delete_record(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Makes several changes at once, or none of them.
pub(super) fn apply_writes(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Takes every record of some collections out.
pub(super) fn clear_records(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}
