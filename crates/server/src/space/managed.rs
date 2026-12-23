//! Asking the app that manages a space who may read and write in it. Its
//! authority has said in the space's policy which app that is, and keeps no
//! list of members itself.

use super::Office;
use crate::oauth::{Errand, Missing, Trouble};
use solarpds_store::space::Hosted;

/// What the app says that someone may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Access {
    /// Whether they may read the space.
    pub read: bool,
    /// Whether what they write counts.
    pub write: bool,
}

/// Asks `app`, which the policy of `space` names, what `repo` may do there:
/// the DID of whoever asks or writes, if that is known. `client_id` is the
/// app they ask through, where that is shown.
///
/// The question is signed by the space's authority, for which the store is
/// taken: it is not to be held. What comes back is a yes or a no from the
/// app, or why there is neither, some of which may pass.
pub(super) fn access(
    _office: Office<'_>,
    _errand: &mut Errand<'_>,
    _space: &Hosted,
    _app: &str,
    _repo: Option<&str>,
    _client_id: Option<&str>,
) -> Result<Access, Missing> {
    Err(Missing::Theirs(Trouble::Unfit("nobody is asked yet")))
}
