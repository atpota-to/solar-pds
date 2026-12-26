//! The `recover` command: an account whose DID names another server, or keys that nobody has
//! any more, comes to this one by a rotation key of its owner's.

use crate::not_made;

/// The command.
pub fn recover(_: &[String]) -> Result<(), String> {
    Err(not_made("recover"))
}
