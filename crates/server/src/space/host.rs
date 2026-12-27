//! Looking after a space: an account here makes one of its own, says who may
//! read and write in it, and ends it.
//!
//! All of these are the authority's own, asked by an app it is signed in to.
//! So each is refused in the same order: for an account that is not active,
//! for what is not written as its lexicon has it, for want of the person's
//! leave, and for a space that is another's, before anything is said of
//! whether there is such a space.
//!
//! What each change does it does in one transaction of the store's. Those who
//! listen to the space are told what became of it with the store still in
//! hand, so that they hear of two changes in the order they were made in.

use super::caller::no_space;
use super::notifier::News;
use super::page::PAGE_BYTES;
use super::{Call, Caller, Given, Office};
use crate::oauth::unix_micros;
use crate::respond::budget::{DELETE, Left, To, UPDATE};
use crate::respond::procedure::{deactivated, json_body, next_rkey, nothing};
use crate::respond::{
    App, Auth, Failure, JSON, Response, field, internal, invalid, log, named, with, writes_closed,
};
use solarpds_drisl::{Value, to_json};
use solarpds_oauth::scope::{ManageOp, SpaceNeed};
use solarpds_space::{Member, Policy, PolicyError};
use solarpds_store::space::{Bound, Hosted, SpaceError};
use solarpds_store::{Error, WriteError};
use solarpds_syntax::{Did, Nsid, RecordKey, SpaceRef};

/// How many members are put on a list, or taken off it, at once.
const MOST_AT_ONCE: usize = 100;

/// Makes a space of the account that asks.
pub(super) fn create_space(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (auth, input) = asked(office, caller, given)?;
    let kind = text(&input, "spaceType")?;
    let kind = Nsid::new(kind).map_err(|_| invalid("spaceType must be a valid NSID"))?;
    let skey = match input.get("skey") {
        Some(_) => text(&input, "skey")?.to_owned(),
        None => next_rkey(),
    };
    let skey = RecordKey::new(&skey).map_err(|_| invalid("skey must be a valid record key"))?;
    let policy = policy(&input)?;
    let space = format!("at:space/{}/{kind}/{skey}", auth.account.did);
    let space = SpaceRef::new(&space).map_err(internal)?;
    auth.may_space(space, SpaceNeed::Manage(ManageOp::Create))?;
    let policy = policy.ok_or_else(unsupported)?;
    change(office, call, auth, |app| {
        let made = app
            .store()
            .space_create(&auth.account, space, &policy, unix_micros())?;
        let authority = &auth.account.did;
        office
            .notifier
            .all_changed(space.as_str(), authority, &made);
        let mut body = b"{".to_vec();
        field(&mut body, "space", space.as_str());
        body.push(b'}');
        Ok(with(200, JSON, body))
    })
}

/// Gives a space another policy: who may read it, whose writes count, and what
/// is published of that.
pub(super) fn update_space(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (auth, input) = asked(office, caller, given)?;
    let space = space(&input)?;
    let policy = policy(&input)?;
    own(auth, space, SpaceNeed::Manage(ManageOp::Update))?;
    let policy = policy.ok_or_else(unsupported)?;
    change(office, call, auth, |app| {
        let hosted = hosted(app, space)?;
        let made = app.store().space_update(&hosted, &policy, unix_micros())?;
        let authority = &auth.account.did;
        office
            .notifier
            .all_changed(space.as_str(), authority, &made);
        Ok(nothing())
    })
}

/// Ends a space. Those who listen to it are owed word of that, and are told
/// by whoever tells others. One that has been ended already is left so.
pub(super) fn delete_space(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (auth, input) = asked(office, caller, given)?;
    let space = space(&input)?;
    own(auth, space, SpaceNeed::Manage(ManageOp::Delete))?;
    change(office, call, auth, |app| {
        let hosted = hosted(app, space)?;
        app.store().space_delete(&hosted, unix_micros())?;
        Ok(nothing())
    })
}

/// A space and its policy.
pub(super) fn get_space(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let auth = signed_in(caller)?;
    let uri = call.params().required("space")?;
    let space = reference(&uri)?;
    own(auth, space, SpaceNeed::ReadSelf)?;
    let app = office.app();
    let hosted = app.store().hosted_space(space)?;
    drop(app);
    let policy = hosted.as_ref().and_then(Hosted::policy);
    let policy = policy.ok_or_else(no_space)?;
    let mut body = b"{".to_vec();
    field(&mut body, "space", space.as_str());
    body.extend_from_slice(b",\"policy\":");
    json(&policy.json(), &mut body)?;
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// Strikes someone's repo off the list of those who write in a space. It is
/// back with its next write, if the policy lets it make one.
pub(super) fn remove_writer(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (auth, input) = asked(office, caller, given)?;
    let space = space(&input)?;
    let repo = text(&input, "repo")?;
    let repo = Did::new(repo).map_err(|_| invalid("repo must be a valid DID"))?;
    own(auth, space, SpaceNeed::Manage(ManageOp::Update))?;
    let left = spend(office, auth, DELETE)?;
    left.on(change(office, call, auth, |app| {
        let hosted = hosted(app, space)?;
        let step = app
            .store()
            .space_writer_remove(&hosted, repo, unix_micros())?;
        if let Some(step) = step {
            let news = News::Removed {
                did: repo.as_str().to_owned(),
            };
            office.notifier.changed(space.as_str(), news, step);
        }
        Ok(nothing())
    }))
}

/// Puts people on a space's list of members, or changes what they may do.
pub(super) fn put_members(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (auth, input) = asked(office, caller, given)?;
    let space = space(&input)?;
    let mut members = Vec::new();
    for member in few(&input, "members")? {
        let says = |name| match member.get(name) {
            Some(Value::Bool(says)) => Ok(*says),
            _ => Err(invalid(format!(
                "each member must have a {name} that is true or false"
            ))),
        };
        let did = text(member, "did")?;
        let did = Did::new(did).map_err(|_| invalid("each member's did must be a valid DID"))?;
        let member = Member {
            read: says("read")?,
            write: says("write")?,
        };
        members.push((did, member));
    }
    own(auth, space, SpaceNeed::Manage(ManageOp::Update))?;
    let left = spend(office, auth, UPDATE * members.len() as u64)?;
    left.on(change(office, call, auth, |app| {
        let hosted = hosted(app, space)?;
        let made = app
            .store()
            .space_members_put(&hosted, &members, unix_micros())?;
        let authority = &auth.account.did;
        office
            .notifier
            .all_changed(space.as_str(), authority, &made);
        Ok(nothing())
    }))
}

/// Takes people off a space's list of members.
pub(super) fn remove_members(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (auth, input) = asked(office, caller, given)?;
    let space = space(&input)?;
    let mut members = Vec::new();
    for did in few(&input, "dids")? {
        let did = match did {
            Value::Text(did) => Did::new(did).ok(),
            _ => None,
        };
        members.push(did.ok_or_else(|| invalid("each of dids must be a valid DID"))?);
    }
    own(auth, space, SpaceNeed::Manage(ManageOp::Update))?;
    let left = spend(office, auth, DELETE * members.len() as u64)?;
    left.on(change(office, call, auth, |app| {
        let hosted = hosted(app, space)?;
        let made = app
            .store()
            .space_members_remove(&hosted, &members, unix_micros())?;
        let authority = &auth.account.did;
        office
            .notifier
            .all_changed(space.as_str(), authority, &made);
        Ok(nothing())
    }))
}

/// Who is on a space's list of members, a page at a time.
pub(super) fn list_members(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let auth = signed_in(caller)?;
    let params = call.params();
    let uri = params.required("space")?;
    let space = reference(&uri)?;
    let limit = params.integer("limit", 1, 1000, 100)?;
    let cursor = params.optional("cursor")?;
    own(auth, space, SpaceNeed::ReadSelf)?;
    let app = office.app();
    let hosted = app.store().hosted_space(space)?.ok_or_else(no_space)?;
    match hosted.policy() {
        Some(Policy::Member { .. }) => {}
        Some(_) => return Err(mismatch()),
        None => return Err(no_space()),
    }
    if cursor.as_deref().is_some_and(|did| Did::new(did).is_err()) {
        return Err(named("InvalidCursor", "Malformed cursor".into()));
    }
    let mut body = b"{\"members\":[".to_vec();
    let (mut count, mut last) = (0, String::new());
    app.store()
        .space_members(&hosted, cursor.as_deref(), &mut |did, member| {
            body.extend_from_slice(if count == 0 { b"{" } else { b",{" });
            field(&mut body, "did", did);
            let (read, write) = (member.read, member.write);
            body.extend_from_slice(format!(",\"read\":{read},\"write\":{write}}}").as_bytes());
            last.clear();
            last.push_str(did);
            count += 1;
            count < limit && body.len() < PAGE_BYTES
        })?;
    drop(app);
    body.push(b']');
    // As in the reference, every page but an empty one says where the next
    // begins, and so the last page is an empty one.
    if count > 0 {
        body.push(b',');
        field(&mut body, "cursor", &last);
    }
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// The account that asks.
fn signed_in(caller: &Caller) -> Result<&Auth, Failure> {
    match caller {
        Caller::Account(auth) => Ok(auth),
        Caller::Stranger => Err(internal("a method of an account's was asked by nobody")),
    }
}

/// The account that asks for a change, and what it asks for. One that is not
/// active may change nothing, whatever it asks.
fn asked<'c>(
    office: Office<'_>,
    caller: &'c Caller,
    given: Given<'_>,
) -> Result<(&'c Auth, Value), Failure> {
    let auth = signed_in(caller)?;
    let status = office.app().store().account_status(&auth.account)?;
    if status.is_some() {
        return Err(deactivated());
    }
    let Given::Json(body) = given else {
        return Err(internal("a method that takes JSON was given none"));
    };
    Ok((auth, json_body(body)?))
}

/// Text that the input has to have.
pub(super) fn text<'v>(input: &'v Value, name: &str) -> Result<&'v str, Failure> {
    match input.get(name) {
        Some(Value::Text(text)) => Ok(text),
        Some(_) => Err(invalid(format!("{name} must be a string"))),
        None => Err(invalid(format!("the input needs a {name}"))),
    }
}

/// A list that the input has to have, of as many as may come at once.
fn few<'v>(input: &'v Value, name: &str) -> Result<&'v [Value], Failure> {
    match input.get(name) {
        Some(Value::Array(all)) if all.len() <= MOST_AT_ONCE => Ok(all),
        Some(Value::Array(_)) => Err(invalid(format!(
            "{name} can have at most {MOST_AT_ONCE} entries"
        ))),
        Some(_) => Err(invalid(format!("{name} must be a list"))),
        None => Err(invalid(format!("the input needs a {name}"))),
    }
}

/// The space that the input names.
pub(super) fn space(input: &Value) -> Result<SpaceRef<'_>, Failure> {
    reference(text(input, "space")?)
}

/// A space by its reference.
pub(super) fn reference(space: &str) -> Result<SpaceRef<'_>, Failure> {
    SpaceRef::new(space).map_err(|_| invalid("space must be a valid reference to a space"))
}

/// The policy that the input gives a space, or none if it is one that this
/// server does not know, which is said only to whoever may give it one.
fn policy(input: &Value) -> Result<Option<Policy>, Failure> {
    let policy = input.get("policy");
    let policy = policy.ok_or_else(|| invalid("the input needs a policy"))?;
    match Policy::read(policy) {
        Ok(policy) => Ok(Some(policy)),
        Err(PolicyError::Unsupported) => Ok(None),
        Err(PolicyError::Invalid(why)) => Err(invalid(why)),
    }
}

/// The refusal of a policy that this server does not know.
fn unsupported() -> Failure {
    named("UnsupportedPolicy", PolicyError::Unsupported.to_string())
}

/// The refusal of what has to do with a list of members, of a space that has
/// none.
fn mismatch() -> Failure {
    named(
        "PolicyMismatch",
        "Space is not governed by the memberspace policy".into(),
    )
}

/// Checks that the person agreed to this app doing `need` in the space, and
/// that the space, if it is there, is theirs.
fn own(auth: &Auth, space: SpaceRef<'_>, need: SpaceNeed<'_>) -> Result<(), Failure> {
    auth.may_space(space, need)?;
    if space.authority().as_str() == auth.account.did {
        Ok(())
    } else {
        Err(named("NotAuthorized", "Not the space authority".into()))
    }
}

/// Takes so many points off what the account may write in spaces in an hour.
/// What changes who is in a space costs what the reference counts for it: the
/// space's repo may have a record of each.
fn spend(office: Office<'_>, auth: &Auth, points: u64) -> Result<Left, Failure> {
    let app = office.app();
    app.budget().spend(&auth.account, To::Space, points, 0)
}

/// The space as it is here, deleted or not.
fn hosted(app: &App, space: SpaceRef<'_>) -> Result<Hosted, SpaceError> {
    let hosted = app.store().hosted_space(space)?;
    hosted.ok_or(SpaceError::NoSpace)
}

/// Makes a change that has been found to be the account's to make, with the
/// store in hand. The session may have been ended while the request came in,
/// so that is asked once more, just before.
fn change(
    office: Office<'_>,
    call: &Call,
    auth: &Auth,
    make: impl FnOnce(&App) -> Result<Response, SpaceError>,
) -> Result<Response, Failure> {
    let app = office.app();
    auth.still_there(&app)?;
    let made = make(&app);
    if let Err(SpaceError::Store(Error::WritesClosed)) = made
        && let Some(refused) = writes_closed(&app, call.name)
    {
        return Ok(refused);
    }
    drop(app);
    let answer = made.map_err(|why| refused(office, &auth.account.did, why))?;
    office.notifier.poke();
    Ok(answer)
}

/// What the store's refusal of a change comes to, for the account `did` that
/// asked for it.
fn refused(office: Office<'_>, did: &str, why: SpaceError) -> Failure {
    match why {
        SpaceError::NoSpace | SpaceError::Deleted => no_space(),
        SpaceError::SpaceExists => named("SpaceAlreadyExists", "Space already exists".into()),
        SpaceError::PolicyMismatch => mismatch(),
        SpaceError::SpacesOff => spaces_off(office, did),
        SpaceError::TooMany(Bound::Spaces) => invalid(
            "The account has as many spaces as it can have here: delete one before making another.",
        ),
        SpaceError::TooMany(Bound::Members) => {
            invalid("The space would have more members than it can have here.")
        }
        SpaceError::BadMember(did) => invalid(format!(
            "{did} cannot be a member: a member is kept under their DID, and this one is too long \
             for that or has a port and a path."
        )),
        SpaceError::Write(WriteError::Deactivated) => deactivated(),
        SpaceError::Store(why) => why.into(),
        other => internal(other),
    }
}

/// The refusal of what needs an account's spaces to be on, when they are not:
/// nobody could check what they read there. The log has it once for each
/// account, for whoever runs the server, who alone can do something about it.
pub(super) fn spaces_off(office: Office<'_>, did: &str) -> Failure {
    if office.memory.spaces.first_off(did) {
        log(format_args!(
            "something in a space was refused to {did}, whose identity names no key for spaces: \
             `solarpds spaces on` adds one"
        ));
    }
    invalid(
        "This account's spaces are not turned on: its identity names no key for them. Whoever runs \
         the server can turn them on with `solarpds spaces on`.",
    )
}

/// Writes a value as JSON.
pub(super) fn json(value: &Value, out: &mut Vec<u8>) -> Result<(), Failure> {
    let mut drisl = Vec::new();
    if !value.encode(&mut drisl) {
        return Err(internal("an answer cannot be written"));
    }
    to_json(&drisl, out).map_err(internal)
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
