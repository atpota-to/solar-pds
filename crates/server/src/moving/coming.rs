//! An account that comes in over the network, through a door that `solarpds let-in`
//! opened.
//!
//! What is not made yet answers as if no door were open: 501, with the command that does
//! it at the machine. Nothing of a body is read for that.

use super::{Call, json, sign_in};
use crate::oauth::unix_micros;
use crate::respond::procedure::text;
use crate::respond::{Auth, Failure, Response, named};
use crate::space::{Given, Office};
use solarpds_drisl::Value;
use solarpds_store::Door;

/// The refusal of whoever brings an account without the pass, whatever else is wrong and
/// whether or not there is a door for that account. Its words say nothing more. How long it
/// takes may, since a pass is only looked at where there is one: that somebody is about to
/// come here is no secret worth more work for every request, and the pass is 120 random bits.
fn needs_the_pass() -> Failure {
    named(
        "InvalidPassword",
        "Give the pass that `solarpds let-in` printed as the new password".into(),
    )
}

/// `com.atproto.server.createAccount`: makes the account that the door is for, inactive,
/// and gives it a session.
///
/// The password has to be the door's pass. That is looked at before anything else is.
pub(super) fn create_account(
    office: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (turn, body) = json(given)?;
    let (Some(did), Some(pass)) = (text(&body, "did"), text(&body, "password")) else {
        return Err(needs_the_pass());
    };
    let door = {
        let app = office.app();
        // The pass of a door out is none here, and is not taken for a sign-in at that one.
        let there = app.store().door(did, unix_micros())?;
        match there.filter(|door| !door.is_out()) {
            Some(_) => sign_in(&app, did, pass)?,
            None => None,
        }
    };
    let door = door.ok_or_else(needs_the_pass)?;
    drop(turn);
    make(office, call, &door, &body)
}

/// Makes the account, once whoever asks has shown the pass of this door.
fn make(_: Office<'_>, call: &Call, _: &Door, _: &Value) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.repo.importRepo`: puts the repo that is sent in the place of the one here.
pub(super) fn import_repo(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.repo.listMissingBlobs`: the blobs that records name and that are not here.
pub(super) fn list_missing_blobs(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.server.checkAccountStatus`: how far the move has got. It is the same for
/// both ways.
pub(super) fn check_account_status(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.identity.getRecommendedDidCredentials`: the DID as it has to be once the
/// account is here.
pub(super) fn recommended(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.identity.submitPlcOperation`: sends the operation that the old server
/// signed, and has the account active once the directory shows it.
pub(super) fn submit_plc_operation(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}

/// `com.atproto.server.activateAccount`: has the account active, if its DID says that it is
/// here.
pub(super) fn activate_account(
    _: Office<'_>,
    call: &Call,
    _: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    Err(call.not_here())
}
