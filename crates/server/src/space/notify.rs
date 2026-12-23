//! Hearing from other servers that something has changed. What is said here
//! is signed by the account it is about, or by the space's authority, whose
//! server sends it.
//!
//! None of these is answered yet.

use super::{Call, Caller, Given, Office};
use crate::respond::{Failure, Response, not_implemented};

/// Someone who writes in a space kept here has written.
pub(super) fn repo_update(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}

/// A space's authority takes back credentials it gave. While writes are
/// closed they are remembered, and the answer is to say it again later.
pub(super) fn credentials_revoked(
    _: Office<'_>,
    _: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(not_implemented())
}
