//! The `delete-account` command: an account that lives elsewhere, or nowhere, and all that is
//! kept of it here goes for good.

use crate::not_made;

/// The command.
pub fn delete_account(_: &[String]) -> Result<(), String> {
    Err(not_made("delete-account"))
}
