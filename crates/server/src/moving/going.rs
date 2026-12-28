//! An account that goes to another server over the network, through a door that `solarpds
//! let-out` opened.
//!
//! What gives the account away is an operation that this server signs. It takes the session
//! of the door and the code, which `let-out --code` prints, and this server writes the
//! operation itself: see [`wish`]. It is on the disk before anybody has it, in the
//! transaction that uses the code up and makes the account inactive. The tool sends it, or
//! has the new server do so. What follows once it has landed is done by whoever looks at it
//! next, which is mostly [`deactivate_account`], the last thing that a tool asks.

mod wish;

use super::asking::{halted, settling};
use super::{Call, door, json, missing_blobs, name, not_for_a_move};
use crate::busy;
use crate::identity::{
    Halt, Present, SPACES_METHOD, Settling, key_of_ours, our_keys, same_address,
};
use crate::oauth::{unix_micros, unix_secs};
use crate::respond::procedure::{nothing, text};
use crate::respond::{
    App, Auth, Failure, JSON, Response, auth_failure, field, internal, invalid, log, named, with,
};
use crate::space::{Given, Office};
use solarpds_drisl::{Value, json_string, to_json};
use solarpds_repo::plc::{self, PDS_KIND, State};
use solarpds_space::KemKey;
use solarpds_store::{Account, By, DoorId, Error, Maker, Settled, Signed, Store};
use wish::Leaving;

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
    if app.doors.is_news(&door.id, "token") {
        log(format_args!(
            "door {} (out) of {}: a token was given to make the account at {aud}",
            name(&door.id),
            auth.account.did
        ));
    }
    Ok(())
}

/// The account of a session at a door, and the door.
fn who(auth: Option<&Auth>) -> Result<(&Account, &DoorId), Failure> {
    let auth = auth.ok_or_else(not_for_a_move)?;
    let (_, door) = auth.moving().ok_or_else(not_for_a_move)?;
    Ok((&auth.account, door))
}

/// This server's address, as it puts it into a DID.
fn our_address(app: &App) -> String {
    let host = app.did().strip_prefix("did:web:").unwrap_or_default();
    ["https://", host].concat()
}

/// The two keys that this server has for an account, by the names that they have in a DID.
fn its_keys(store: &Store, account: &Account) -> Result<Vec<(&'static str, String)>, Error> {
    let signing = store.signing_key_public(account)?;
    let spaces = store.kem_key(account)?;
    let spaces = spaces.and_then(|secret| KemKey::from_bytes(&secret));
    let signing = signing.map(|key| ("atproto", key.to_did_key()));
    let spaces = spaces.map(|key| (SPACES_METHOD, key.public().to_did_key()));
    Ok(signing.into_iter().chain(spaces).collect())
}

/// `com.atproto.identity.getRecommendedDidCredentials`: what this server is in the DID, so
/// that a tool knows what to take out.
pub(super) fn recommended(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let (account, _) = who(auth)?;
    let now = settling(office, |s| s.seen(&account.did)).map_err(halted)?;
    let listed = now.seen.chain.rotation_keys();
    let app = office.app();
    let mut body = vec![b'{'];
    // A `did:web` has none, and no word for them.
    if !now.log.is_empty() {
        body.extend_from_slice(b"\"rotationKeys\":[");
        for key in our_keys(app.store())? {
            if listed.contains(&key) {
                separate(&mut body);
                json_string(&key, &mut body);
            }
        }
        body.extend_from_slice(b"],");
    }
    body.extend_from_slice(b"\"verificationMethods\":{");
    for (name, key) in its_keys(app.store(), account)? {
        separate(&mut body);
        field(&mut body, name, &key);
    }
    body.extend_from_slice(b"},\"services\":{\"atproto_pds\":{");
    field(&mut body, "type", PDS_KIND);
    body.push(b',');
    field(&mut body, "endpoint", &our_address(&app));
    body.extend_from_slice(b"}}}");
    Ok(with(200, JSON, body))
}

/// Puts a comma after what is before, if something is.
fn separate(body: &mut Vec<u8>) {
    if !body.ends_with(b"{") && !body.ends_with(b"[") {
        body.push(b',');
    }
}

/// `com.atproto.identity.requestPlcOperationSignature`: says in the log how the code for the
/// signature is made. No letter is sent: there is no address to send one to, and whoever is
/// to have the code is at the machine.
pub(super) fn request_plc_operation_signature(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let (account, door) = who(auth)?;
    if office.app().doors.is_news(door, "code") {
        log(format_args!(
            "door {1} (out) of {0}: a tool asks for the code. If that is you: `solarpds let-out \
             <store> {0} --code` prints one",
            account.did,
            name(door)
        ));
    }
    Ok(nothing())
}

/// `com.atproto.identity.signPlcOperation`: signs the operation that names the other server,
/// for the code.
///
/// The same request with the same code is given the same operation for as long as the door
/// is open: the answer may have been lost on its way.
pub(super) fn sign_plc_operation(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (account, door) = who(auth)?;
    let id = name(door);
    // Whoever is at the tool sees why, and is not always who is at the machine.
    let failed = |failure: &Failure| {
        if !office.app().doors.is_news(door, "refused") {
            return;
        }
        let did = &account.did;
        let why = solarpds_fetch::printable(failure.message.as_bytes(), 600);
        log(format_args!(
            "door {id} (out) of {did}: nothing was signed: {why}"
        ));
    };
    let (code, wish) = asked(given).inspect_err(failed)?;
    let signed = settling(office, |s| {
        if account.did.starts_with("did:web:") {
            return Err(to_publish(office, s, account, &wish));
        }
        let code = code.ok_or_else(|| wrong_code("the request has no code, as `token`"))?;
        // What was signed before may have landed by now, or be dead.
        s.settle(&account.did).map_err(halted)?;
        let mut signed = None;
        let act = &mut |now: &Present| {
            let operation = operation(&office.app(), account, now, &wish)?;
            all_can_go(office, account, now)?;
            signed = Some(s.keep(now, &operation, By::LetOut(&code))?);
            Ok(())
        };
        let now = s.acting(&account.did, act).map_err(|why| match why {
            Halt::Store(why @ Error::WrongCode) => wrong_code(&why.to_string()),
            why => halted(why),
        })?;
        Ok((now, signed))
    });
    let (now, signed) = signed.inspect_err(failed)?;
    let signed = signed.ok_or_else(not_for_a_move)?.signed;
    office.app().events().poke();
    if now
        .before
        .operation
        .is_none_or(|kept| kept.signed != signed)
    {
        say_what_was_signed(&account.did, &id, &signed, now.seen.chain.rotation_keys());
    }

    let mut body = b"{\"operation\":".to_vec();
    to_json(signed.bytes(), &mut body).map_err(internal)?;
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// Writes down what an operation that was signed makes of a DID that had these rotation keys
/// `before`.
fn say_what_was_signed(did: &str, door: &str, signed: &Signed, before: &[String]) {
    let state = signed.state();
    let new = state
        .rotation_keys
        .iter()
        .filter(|key| !before.contains(key));
    log(format_args!(
        "door {door} (out) of {did}: signed. Once the PLC directory has it the DID names {}, as \
         {}, with these new rotation keys: {}. The operation is {}",
        state.pds().unwrap_or("no server"),
        state.handle().unwrap_or("nobody"),
        Vec::from_iter(new.map(String::as_str)).join(", "),
        signed.cid()
    ));
}

/// The refusal of a code, by the name that the reference gives it.
fn wrong_code(why: &str) -> Failure {
    let mut message = String::from(why);
    message.push_str(". `solarpds let-out ... --code`, at the machine, prints one");
    named("InvalidToken", message)
}

/// The code and the wish in a request.
fn asked(given: Given<'_>) -> Result<(Option<String>, State), Failure> {
    let (_turn, body) = json(given)?;
    let code = text(&body, "token").map(str::to_owned);
    Ok((code, wish::of(body).map_err(invalid)?))
}

/// The operation that is signed for a wish. Nothing of it hangs on when it is made, so it is
/// the very same each time.
fn operation(app: &App, account: &Account, now: &Present, wish: &State) -> Result<Value, Halt> {
    let unfit = |why: &str| Halt::Unfit(why.to_owned());
    let store = app.store();
    let state = now.state.as_ref();
    let state = state.ok_or_else(|| unfit("the DID has been ended"))?;
    if !now.before.is_named_by(&now.seen) {
        return Err(unfit(
            "the DID does not name the key that this server has for the account, which is at \
             another by now",
        ));
    }
    let leaving = leaving(store, account, now)?;
    let wanted = leaving.state(state, wish).map_err(Halt::Unfit)?;
    let key = key_of_ours(store, &state.rotation_keys)?;
    let last = now.log.last().and_then(plc::cid);
    key.zip(last)
        .and_then(|(key, last)| plc::sign(&wanted.operation(Some(&last)), &key))
        .ok_or_else(|| unfit("the operation cannot be written"))
}

/// Refuses an account that has records with blobs that are not here, unless its owner lets
/// it go without those.
fn all_can_go(office: Office<'_>, account: &Account, now: &Present) -> Result<(), Halt> {
    let door = now.before.door.as_ref().ok_or(Error::NoDoor)?;
    if door.terms.leave_missing_blobs {
        return Ok(());
    }
    let missing = missing_blobs(office, account)?;
    if missing == 0 {
        return Ok(());
    }
    let to = door.terms.to.as_ref().map(|to| to.address.as_str());
    Err(Halt::Unfit(format!(
        "{missing} of the blobs that the account's records name are not here, and would be \
         missing there: `solarpds let-out ... --to {} --leave-missing-blobs` lets it go \
         without them",
        to.unwrap_or("<address>")
    )))
}

/// What a wish is held against, by the door that there was when the DID was read.
fn leaving<'a>(store: &Store, account: &Account, now: &'a Present) -> Result<Leaving<'a>, Error> {
    let door = now.before.door.as_ref().ok_or(Error::NoDoor)?;
    let mut ours = our_keys(store)?;
    ours.extend(its_keys(store, account)?.into_iter().map(|(_, key)| key));
    // And those that wait to be the account's: nobody has any business with them there.
    if let Some(next) = store.next_keys(&account.did)? {
        ours.push(next.signing.public().to_did_key());
        ours.extend(next.kem_public().map(|key| key.to_did_key()));
    }
    Ok(Leaving {
        from: now.seen.chain.server(),
        to: door.terms.to.as_ref().ok_or(Error::NoDoor)?,
        terms: &door.terms,
        ours,
    })
}

/// What is said of a `did:web`, which no operation changes: the document that its owner is to
/// publish, whatever code came with the request.
fn to_publish(office: Office<'_>, s: &Settling<'_>, account: &Account, wish: &State) -> Failure {
    let now = match s.seen(&account.did) {
        Ok(now) => now,
        Err(why) => return halted(why),
    };
    let theirs = leaving(office.app().store(), account, &now).map(|leaving| leaving.theirs(wish));
    let theirs = match theirs {
        Ok(Ok(theirs)) => theirs,
        Ok(Err(why)) => return invalid(why),
        Err(why) => return why.into(),
    };
    let present = Value::decode(&now.seen.document).ok();
    match theirs.with(&[]).document(&account.did, present.as_ref()) {
        Some((url, document)) => invalid(format!(
            "{} has no operations, so nothing is signed for it. Publish this at {url} and go on \
             from there:\n{document}",
            account.did
        )),
        None => invalid("the document of the DID cannot be written"),
    }
}

/// `com.atproto.server.deactivateAccount`: says whether the account has left, and does what
/// follows if so. It is inactive from the signature on.
pub(super) fn deactivate_account(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let (account, door) = who(auth)?;
    if !matches!(json(given)?.1.get("deleteAfter"), None | Some(Value::Null)) {
        return Err(invalid(
            "nothing is deleted here by itself, at whatever time: `solarpds delete-account`, at \
             the machine, does that",
        ));
    }
    let is_so = {
        let app = office.app();
        let there = app.store().door(&account.did, unix_micros())?;
        there.is_none_or(|there| there.id != *door)
            && app.store().account_status(account)?.is_some()
    };
    if is_so {
        // It has left, and what follows was done when somebody else found that out.
        return Ok(nothing());
    }
    let settled = settling(office, |s| left(office, s, account))?;
    office.app().events().poke();
    let what = match settled {
        Settled::Waits | Settled::InTheWay(_) => {
            "a tool is done with the account, which is inactive. The PLC directory does not show \
             yet what was signed"
        }
        _ => "the account has left, and everybody is signed out here",
    };
    if office.app().doors.is_news(door, "left") {
        log(format_args!(
            "door {} (out) of {}: {what}",
            name(door),
            account.did
        ));
    }
    Ok(nothing())
}

/// Settles an account that a tool says has left, and refuses if it has not.
fn left(office: Office<'_>, s: &Settling<'_>, account: &Account) -> Result<Settled, Failure> {
    let did = account.did.as_str();
    let kept = office.app().store().before(did)?.operation;
    let is_signed = kept.is_some_and(|kept| kept.maker == Maker::LetOut);
    if is_signed {
        // The tool has sent it since the directory was asked last.
        s.ask_anew();
    }
    match s.settle(did) {
        Ok((settled @ (Settled::Landed(_) | Settled::Waits | Settled::InTheWay(_)), _)) => {
            return Ok(settled);
        }
        Ok(_) => {}
        // It is inactive already, which is all that was asked. What follows can wait.
        Err(Halt::Unread(_)) if is_signed => return Ok(Settled::Waits),
        Err(why) => return Err(halted(why)),
    }
    let mut done = None;
    let act = &mut |now: &Present| {
        let here = our_address(&office.app());
        let is_here = |server| same_address(server, &here);
        if now.before.is_named_by(&now.seen) || now.seen.chain.server().is_none_or(is_here) {
            return Err(Halt::Unfit(format!(
                "{did} still names this server, so the account stays active here"
            )));
        }
        done = Some(busy::write(office.mutex(), busy::REQUEST, &mut |store| {
            store.left(&now.before, &now.seen, unix_micros())
        })?);
        Ok(())
    };
    s.acting(did, act).map_err(halted)?;
    Ok(Settled::Landed(done.unwrap_or_default()))
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests;
