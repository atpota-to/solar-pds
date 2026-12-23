//! Looking after a space: an account here makes one of its own, says who may
//! join it, and ends it.
//!
//! None of these is answered yet.

use super::{Call, Caller, Given, Office};
use crate::respond::{Failure, Response, not_implemented};

/// Makes a space.
pub(super) fn create_space(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Changes who may join it, or what it is called.
pub(super) fn update_space(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Ends it, and lets those who listen to it know.
pub(super) fn delete_space(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// What is said of it.
pub(super) fn get_space(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Strikes someone's repo off the list of those who write there.
pub(super) fn remove_writer(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Lets people in, or changes what those who are in may do.
pub(super) fn put_members(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Puts people out.
pub(super) fn remove_members(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// Who is in, a page at a time.
pub(super) fn list_members(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}
