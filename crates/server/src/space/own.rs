//! What an account's own sessions ask of it about spaces, and nobody else
//! does: which ones it is in, and a token to be let into one with.

use super::page::Page;
use super::reads::{bad_cursor, space_named};
use super::{Call, Caller, Given, Office};
use crate::oauth::{random, unix_secs};
use crate::respond::procedure::deactivated;
use crate::respond::{Auth, Failure, JSON, Response, field, internal, invalid, with};
use solarpds_drisl::{Value, to_json};
use solarpds_oauth::scope::{SpaceNeed, SpaceTarget};
use solarpds_space::{Kind, delegation_claims};
use solarpds_store::{Account, Error, Store};
use solarpds_syntax::{Did, Nsid, SpaceRef};

/// The account whose session is asking. The table lets no one else in.
fn owner(caller: &Caller) -> Result<&Auth, Failure> {
    match caller {
        Caller::Account(auth) => Ok(auth),
        Caller::Stranger => Err(internal("a stranger was let in to an account's spaces")),
    }
}

/// The spaces the account has a repo in, or keeps, by name.
///
/// What an app has to have been let do goes by the filters it gives: a list
/// of every space takes a scope for every space. A list says that they are
/// there and what the account's own repos are at, and no more.
pub(super) fn list_spaces(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let authority = params.optional("spaceDid")?;
    let authority = match authority.as_deref() {
        Some(did) => Some(Did::new(did).map_err(|_| invalid("spaceDid must be a DID"))?),
        None => None,
    };
    let kind = params.optional("spaceType")?;
    let kind = match kind.as_deref() {
        Some(kind) => Some(Nsid::new(kind).map_err(|_| invalid("spaceType must be a valid NSID"))?),
        None => None,
    };
    let limit = params.integer("limit", 1, 100, 50)?;
    let cursor = params.optional("cursor")?;

    let auth = owner(caller)?;
    let target = SpaceTarget::listed(
        kind.as_ref().map(Nsid::as_str),
        authority.as_ref().map(Did::as_str),
    );
    auth.may_space(target, SpaceNeed::ReadSelf)?;
    let cursor = cursor.as_deref();
    if cursor.is_some_and(|cursor| SpaceRef::new(cursor).is_err()) {
        return Err(bad_cursor());
    }

    let mut page = Page::new("spaces", limit);
    office.app().store().snapshot(|store| {
        let mut each = |space: &str| {
            page.add(space.to_owned(), |out| {
                write_space(out, store, &auth.account, space)
            })
        };
        store.spaces_of(&auth.account, authority, kind, cursor, &mut each)
    })?;
    let mut out = page.end()?;
    out.push(b'}');
    Ok(with(200, JSON, out))
}

/// Adds one of the spaces: its name, what the account's repo in it is at if
/// it has one, and what the space itself is at if it is the account's own.
fn write_space(
    out: &mut Vec<u8>,
    store: &Store,
    account: &Account,
    name: &str,
) -> Result<(), Failure> {
    let space =
        SpaceRef::new(name).map_err(|_| internal(Error::Corrupt("a stored space's name")))?;
    out.push(b'{');
    field(out, "space", name);
    if let Some(head) = store.space_head(account, space)? {
        out.push(b',');
        field(out, "repoRev", &head.rev.to_string());
        let mut data = Vec::with_capacity(40);
        Value::Bytes(head.data.to_vec()).encode(&mut data);
        out.extend_from_slice(b",\"data\":");
        to_json(&data, out).map_err(internal)?;
    }
    if space.authority().as_str() == account.did
        && let Some(rev) = store.hosted_space(space)?.and_then(|hosted| hosted.rev)
    {
        out.push(b',');
        field(out, "spaceRev", &rev.to_string());
    }
    out.push(b'}');
    Ok(())
}

/// A token with which an app asks a space's authority for a credential in the
/// account's name.
///
/// Whether there is such a space, and whether the account may read it, is for
/// the authority to say. The token is good once and for a minute, and says
/// nothing but that the account sent whoever has it.
pub(super) fn get_delegation_token(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let space = params.required("space")?;
    let space = space_named(&space)?;

    let auth = owner(caller)?;
    let app = office.app();
    if app.store().account_status(&auth.account)?.is_some() {
        return Err(deactivated());
    }
    auth.may_space(space, SpaceNeed::Read)?;
    let did = &auth.account.did;
    let iss = Did::new(did).map_err(|_| internal(Error::Corrupt("an account's DID is not one")))?;
    let id = random::<16>().map_err(internal)?;
    let id: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
    let claims = delegation_claims(iss, space, &id, unix_secs());
    let token = app
        .store()
        .space_sign(&auth.account, Kind::Delegation, &claims)?
        .ok_or_else(|| internal(format_args!("{did} has no signing key here")))?;
    drop(app);

    let mut out = b"{".to_vec();
    field(&mut out, "token", &token);
    out.push(b'}');
    Ok(with(200, JSON, out))
}
