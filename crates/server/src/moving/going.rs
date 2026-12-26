//! An account that goes to another server over the network, through a door that `solarpds
//! let-out` opened.
//!
//! What is not made yet answers as if no door were open: 501, with the command that does
//! it at the machine. Nothing of a body is read for that.

use super::{Call, door, name, not_for_a_move};
use crate::oauth::unix_secs;
use crate::respond::{App, Auth, Failure, Response, auth_failure, log, named};
use crate::space::{Given, Office};

/// What a service token of a move is for, and nothing else.
const CREATE_ACCOUNT: &str = "com.atproto.server.createAccount";

/// How long such a token may last, in seconds: five minutes.
const TOKEN_SECS: u64 = 300;

/// Checks what a session of the move asks a service token for: to make the account at the
/// server that the door leads to, now. Whoever has such a token can do that, so each one
/// is in the log.
pub(crate) fn may_have_token(
    app: &App,
    auth: &Auth,
    aud: &str,
    lxm: Option<&str>,
    exp: u64,
) -> Result<(), Failure> {
    let door = door(app, auth)?.ok_or_else(not_for_a_move)?;
    let to = door.terms.to.as_ref().ok_or_else(not_for_a_move)?;
    if lxm != Some(CREATE_ACCOUNT) || aud != to.server {
        return Err(auth_failure(
            403,
            "Forbidden",
            "This session gets a token for createAccount at the server that the account goes to, \
             and no other",
        ));
    }
    if exp > unix_secs().saturating_add(TOKEN_SECS) {
        return Err(named(
            "BadExpiration",
            "a token for a move lasts for five minutes at most".into(),
        ));
    }
    log(format_args!(
        "door {} (out) of {}: a token was given to make the account at {aud}",
        name(&door.id),
        auth.account.did
    ));
    Ok(())
}

/// `com.atproto.identity.getRecommendedDidCredentials`: what this server is in the DID, so
/// that a tool knows what to take out.
pub(super) fn recommended(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.identity.requestPlcOperationSignature`: says in the log how the code for the
/// signature is made.
pub(super) fn request_plc_operation_signature(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.identity.signPlcOperation`: signs the operation that names the other server,
/// for the code.
pub(super) fn sign_plc_operation(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.server.deactivateAccount`: says whether the account has left.
pub(super) fn deactivate_account(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}
