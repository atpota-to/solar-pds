//! An account that comes in over the network, through a door that `solarpds let-in`
//! opened.
//!
//! A tool has the account made here, inactive and with keys of its own, copies the repo, the
//! preferences and the blobs into it, and brings the operation that the old server signed.
//! That operation, once the directory shows it, is what makes the account active, and nothing
//! else does: every answer on the way here says how it stands and changes nobody's mind.
//!
//! Nothing here takes the tool's word, or the old server's. The pass says that the owner
//! wants the account here, the DID says whose key signed the token and the repo, and what
//! the operation makes of the DID is held against what this server would have it be.

use super::asking::{halted, seen, settling};
use super::{Call, door, json, missing_blobs, name, not_for_a_move, sign_in, tokens};
use crate::identity::{
    End, Halt, KEYS_BEFORE, LEFT_THERE, Part, Present, is_at, keys_before, left_to_do, told,
};
use crate::oauth::{hold, unix_micros};
use crate::respond::auth::auth_failure;
use crate::respond::procedure::{nothing, session_answer, text};
use crate::respond::{App, Auth, Failure, JSON, Response, internal, invalid, log, named, with};
use crate::space::{Given, Office, ServiceToken, receive, rewind};
use solarpds_drisl::{Cid, Value, to_json};
use solarpds_repo::plc::{self, State};
use solarpds_repo::{CarReader, Commit, Curve, PublicKey, SigningKey, empty_tree};
use solarpds_store::{
    Account, By, Door, Error, Here, ImportError, ImportOptions, Maker, Settled, Store, WriteError,
};
use std::fmt::{Arguments, Write};
use std::io::Read;
use std::sync::Mutex;

/// How far ahead of this machine's clock the revision of a repo that comes may be.
const CLOCK_LEEWAY_MICROS: u64 = 5 * 60 * 1_000_000;

/// How much memory a repo that is taken in has for pages of the store, and as much again for
/// those of the file that its blocks wait in, in KiB.
const CACHE_KIB: u32 = 1024;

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

/// Writes down what came through a door, but for something of the same `sort` as a moment ago.
fn note(office: Office<'_>, door: &Door, did: &str, sort: &'static str, what: Arguments<'_>) {
    if office.app().doors.is_news(&door.id, sort) {
        write_down(door, did, what);
    }
}

/// Writes down something of a door.
fn write_down(door: &Door, did: &str, what: Arguments<'_>) {
    log(format_args!(
        "door {} (in) of {did}: {what}",
        name(&door.id)
    ));
}

/// The session that a request is from, and its door as it is now.
fn at_the_door<'a>(app: &App, auth: Option<&'a Auth>) -> Result<(&'a Auth, Box<Door>), Failure> {
    let auth = auth.ok_or_else(not_for_a_move)?;
    let door = door(app, auth)?.ok_or_else(not_for_a_move)?;
    Ok((auth, door))
}

/// This server's part of the DID of an account that comes here.
struct Ours {
    signing: PublicKey,
    spaces: Option<PublicKey>,
    rotation: Vec<String>,
    handle: Option<String>,
}

impl Ours {
    /// By what is here of the account, and what its owner said when they opened the door.
    fn of(store: &Store, account: &Account, door: &Door) -> Result<Ours, Error> {
        let spaces = store.kem_key(account)?;
        let spaces = spaces.and_then(|key| SigningKey::from_bytes(Curve::P256, &key).ok());
        let mut rotation = door.terms.recovery_keys.clone();
        rotation.push(store.plc_rotation_key()?.public().to_did_key());
        Ok(Ours {
            signing: store.signing_key_public(account)?.ok_or(Error::OtherKey)?,
            spaces: spaces.map(|key| key.public()),
            rotation,
            handle: door.terms.handle.clone(),
        })
    }

    fn part<'a>(&'a self, address: &'a str) -> Part<'a> {
        Part {
            address,
            signing: &self.signing,
            spaces: self.spaces.as_ref(),
            rotation: &self.rotation,
            handle: self.handle.as_deref(),
        }
    }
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
    let (did, handle) = (did.to_owned(), text(&body, "handle").map(str::to_owned));
    drop(body);
    drop(turn);
    make(office, call, &door, &did, handle.as_deref())
}

/// Makes the account, once whoever asks has shown the pass of this door. Asked again, or for
/// an account that is here from before, that one is given another session.
fn make(
    office: Office<'_>,
    call: &Call,
    door: &Door,
    did: &str,
    handle: Option<&str>,
) -> Result<Response, Failure> {
    let mut made = None;
    let done = settling(office, |s| {
        // What the old server signed may have landed since it was sent from here.
        s.settle(did)?;
        s.acting(did, &mut |now| {
            may_come(office, call, now, handle).map_err(|why| {
                made = Some(Err(why));
                Halt::Unfit(String::new())
            })?;
            let app = office.app_to_write()?;
            let store = app.store();
            // The door may have been closed meanwhile, and another opened.
            let there = store.door(did, unix_micros())?;
            let there = there.filter(|there| there.id == door.id);
            let there = there.ok_or(Error::NoDoor)?;
            let account = match (&now.before.operation, store.account(did)?) {
                // It was sent already, by the keys that are here. There is no way back
                // from that but to go on.
                (Some(kept), Some(account)) if kept.maker == Maker::LetIn => account,
                _ => store
                    .account_arrives(&now.before, &now.seen, unix_micros())
                    .map_err(|why| match why {
                        WriteError::Store(why) => Halt::Store(why),
                        why => Halt::Unfit(why.to_string()),
                    })?,
            };
            made = Some(tokens(&app, did, &there).and_then(|(access, refresh)| {
                session_answer(&app, &account, Some((&access, &refresh)))
            }));
            Ok(())
        })
    });
    match (made, done) {
        (Some(Err(why)), _) => Err(why),
        (_, Err(why)) => Err(halted(why)),
        (made, Ok(_)) => {
            let what = format_args!("the account is here, and not active");
            note(office, door, did, "here", what);
            made.unwrap_or_else(|| Err(internal("no account was made")))
        }
    }
}

/// Whether an account may come here now, by what its DID says: it is not here already, the
/// server that it is at has signed that it is to come, and it comes with the door's handle.
fn may_come(
    office: Office<'_>,
    call: &Call,
    now: &Present,
    handle: Option<&str>,
) -> Result<(), Failure> {
    let exists = |words: &'static str| named("AlreadyExists", words.into());
    let before = &now.before;
    if before.account == Here::Active {
        let words = format!("This account is active here already. {LEFT_THERE}");
        return Err(named("AlreadyExists", words));
    }
    if before.account != Here::No && before.is_named_by(&now.seen) {
        return Err(exists(
            "This account is here already, and its DID names this server: sign in with the pass and \
             ask for com.atproto.server.activateAccount",
        ));
    }
    let token = ServiceToken::of(office.memory, &call.credentials, call.line.name)?;
    let refused = |error, words| Err(auth_failure(401, error, words));
    if token.iss != before.did {
        return refused(
            "BadJwtIss",
            "The token is not of the account that is to come here",
        );
    }
    if token.aud.as_deref() != Some(office.app().did()) {
        return refused("BadJwtAudience", "The token is for another server");
    }
    let key = now.seen.chain.signing_key().map(PublicKey::from_did_key);
    if !key.is_some_and(|key| key.is_ok_and(|key| token.is_by(&key))) {
        return refused(
            "BadJwtSignature",
            "The token is not signed with the key that the account's DID names",
        );
    }
    let kept = before.door.as_ref();
    let kept = kept.and_then(|door| door.terms.handle.as_deref());
    let to_have = kept.or(now.seen.handle.as_deref());
    if let (Some(handle), Some(to_have)) = (handle, to_have)
        && !handle.eq_ignore_ascii_case(to_have)
    {
        let did = &before.did;
        return Err(invalid(format!(
            "The account comes with the handle {to_have}. For another one: solarpds let-in <store> \
             {did} --hostname <name> --handle <handle>"
        )));
    }
    Ok(())
}

/// Whether the account has a repo that was brought, now or before, and not only the empty one
/// that it was made with here.
pub(crate) fn has_repo(store: &Store, account: &Account) -> Result<bool, Error> {
    Ok(account.data != empty_tree().0 || store.known(&account.did)?.import.is_some())
}

/// `com.atproto.repo.importRepo`: puts the repo that is sent in the place of the one here.
///
/// It is read into a file as it comes, and taken from there over a connection of its own, so
/// that everybody else is answered meanwhile. That is done with one at a time: any other
/// waits in its file.
pub(super) fn import_repo(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    given: Given<'_>,
) -> Result<Response, Failure> {
    static TURN: Mutex<()> = Mutex::new(());
    let auth = auth.ok_or_else(not_for_a_move)?;
    let did = auth.account.did.as_str();
    let mut file = receive(office, auth, given)?;
    let root = root(&mut file)?;
    let _turn = hold(&TURN);
    {
        let app = office.app();
        at_the_door(&app, Some(auth))?;
        let here = app.store().account(did)?.ok_or(Error::NoSuchAccount)?;
        // A tool that begins again brings it again, also once the operation is sent.
        if here.commit == root && has_repo(app.store(), &here)? {
            return Ok(nothing());
        }
    }

    let now = settling(office, |s| s.ready(did)).map_err(not_ready)?;
    let key = now.seen.chain.signing_key().map(PublicKey::from_did_key);
    let Some(Ok(key)) = key else {
        return Err(invalid(
            "The account's DID names no key that a repo is signed with",
        ));
    };
    let keys_before = keys_before(&now.log, KEYS_BEFORE);
    let (door, mut store) = {
        let app = office.app();
        let (_, door) = at_the_door(&app, Some(auth))?;
        (door, app.store().another()?)
    };
    store.set_cache_kib(CACHE_KIB)?;
    let options = ImportOptions {
        expect_did: Some(did),
        key: Some(&key),
        keys_before: &keys_before,
        latest_rev_micros: Some(unix_micros() + CLOCK_LEEWAY_MICROS),
        deactivated: true,
    };
    let done = store.bring_repo(&mut file, &options, &door.id, unix_micros());
    let done = match done {
        Ok(done) => done,
        // The door may have been closed meanwhile, or the account be active.
        Err(why) => {
            at_the_door(&office.app(), Some(auth))?;
            return Err(not_taken(did, why));
        }
    };
    let account = &done.account;
    let commit = Commit::decode(&store.commit_bytes(account)?);
    let is_newest = commit.is_ok_and(|commit| commit.verify(&key).is_ok());
    let gone = match done.gone {
        0 => String::new(),
        gone => {
            format!(". {gone} records that were here are not in it, or not like this, and are gone")
        }
    };
    note(
        office,
        &door,
        did,
        "repo",
        format_args!(
            "its repo is here: {} records at revision {} of {}, signed with the key that its DID \
             {}{gone}",
            done.records,
            account.rev,
            solarpds_repo::datetime(account.rev.timestamp_micros()),
            if is_newest { "names" } else { "named before" }
        ),
    );
    Ok(nothing())
}

/// What a tool is told that asks for something else while the operation is on its way that it
/// has brought.
fn not_ready(why: Halt) -> Failure {
    match why {
        Halt::Store(Error::OnItsWay(Maker::LetIn)) => invalid(
            "The operation that has the account come here is on its way: \
             com.atproto.identity.submitPlcOperation with the same one goes on with it, and \
             `solarpds let-in <store> <did> --close` gives it up",
        ),
        why => halted(why),
    }
}

/// The commit that a repo in a file is of, by its head. The file is at its start again after.
fn root(file: &mut std::fs::File) -> Result<Cid, Failure> {
    let mut head = Vec::new();
    let read = file.by_ref().take(4096).read_to_end(&mut head);
    read.map_err(Error::Io)?;
    rewind(file)?;
    let car = CarReader::new(&head).map_err(|e| invalid(e.to_string()))?;
    let root = car.roots().first().copied();
    root.ok_or_else(|| invalid(ImportError::NoRoot.to_string()))
}

/// What a tool is told of a repo that was not taken in.
fn not_taken(did: &str, why: ImportError) -> Failure {
    let more = match &why {
        ImportError::Store(_) => "",
        ImportError::MissingCommit(_)
        | ImportError::MissingRecord { .. }
        | ImportError::Tree(_) => ". Send the whole repo, without `since`",
        ImportError::OnlyHere { .. } => {
            ". If they may go: solarpds let-in <store> <did> --hostname <name> --replace-posts"
        }
        _ => ". Nothing of it was kept",
    };
    match why {
        ImportError::Store(why) => why.into(),
        why => invalid(format!("The repo of {did} was not taken in: {why}{more}")),
    }
}

/// `com.atproto.repo.listMissingBlobs`: the blobs that records name and that are not here.
pub(super) fn list_missing_blobs(
    office: Office<'_>,
    call: &Call,
    auth: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let limit = params.integer("limit", 1, 1000, 500)?;
    let after = params.optional("cursor")?;
    let after = after.map(|cid| Cid::parse(&cid)).transpose();
    let after = after.map_err(|_| invalid("cursor must be a CID"))?;
    let app = office.app();
    let (auth, _) = at_the_door(&app, auth)?;
    let account = &auth.account;
    let limit = u32::try_from(limit).unwrap_or(u32::MAX);
    let missing = app
        .store()
        .missing_blobs_after(account, after.as_ref(), limit)?;
    let mut body = String::from("{");
    if let Some((last, _)) = missing.last() {
        let _ = write!(body, "\"cursor\":\"{last}\",");
    }
    body.push_str("\"blobs\":[");
    for (n, (cid, path)) in missing.iter().enumerate() {
        let comma = if n > 0 { "," } else { "" };
        // No path that is a record's has a character that JSON would want written otherwise.
        let _ = write!(
            body,
            "{comma}{{\"cid\":\"{cid}\",\"recordUri\":\"at://{}/{path}\"}}",
            account.did
        );
    }
    body.push_str("]}");
    Ok(with(200, JSON, body.into_bytes()))
}

/// `com.atproto.server.checkAccountStatus`: how far the move has got. It is the same for
/// both ways, and says all of it always: a tool reads from the number of records whether a
/// repo has come.
pub(super) fn check_account_status(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let did = auth.ok_or_else(not_for_a_move)?.account.did.as_str();
    let now = seen(office, did).ok();
    // What is counted here may be millions of blobs: nobody waits for that.
    let store = {
        let app = office.app();
        at_the_door(&app, auth)?;
        app.store().another()?
    };
    let account = store.account(did)?.ok_or(Error::NoSuchAccount)?;
    // What cannot be read is not known to be so.
    let is_valid = match &now {
        Some(now) => is_at(&store, now, &office.memory.origin)?.is_ok(),
        None => false,
    };
    let (nodes, records) = store.counts_of(&account)?;
    let blobs = store.referenced_blob_count(&account)?;
    let missing = store.missing_blob_count(&account)?;
    let settings = store.preferences(&account)?;
    let settings = match settings.as_deref().map(Value::decode) {
        Some(Ok(Value::Array(list))) => list.len(),
        _ => 0,
    };
    let body = format!(
        "{{\"activated\":{},\"validDid\":{is_valid},\"repoCommit\":\"{}\",\"repoRev\":\"{}\",\
         \"repoBlocks\":{},\"indexedRecords\":{records},\"privateStateValues\":{settings},\
         \"expectedBlobs\":{blobs},\"importedBlobs\":{}}}",
        store.account_status(&account)?.is_none(),
        account.commit,
        account.rev,
        nodes + records + 1,
        blobs.saturating_sub(missing)
    );
    Ok(with(200, JSON, body.into_bytes()))
}

/// `com.atproto.identity.getRecommendedDidCredentials`: the DID as it has to be once the
/// account is here, which is as it is now with this server's part put in. So whatever else
/// it has stays, if a tool copies this as it is.
pub(super) fn recommended(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let did = auth.ok_or_else(not_for_a_move)?.account.did.as_str();
    let now = seen(office, did).map_err(halted)?;
    if now.is_ended() {
        return Err(invalid("The account's DID has been ended"));
    }
    let app = office.app();
    let (auth, door) = at_the_door(&app, auth)?;
    let mut ours = Ours::of(app.store(), &auth.account, &door)?;
    let is_web = now.state.is_none();
    let state = now.state.unwrap_or_else(|| State {
        rotation_keys: Vec::new(),
        verification_methods: Vec::new(),
        also_known_as: Vec::new(),
        services: Vec::new(),
    });
    ours.handle = ours.handle.or(now.seen.handle);
    let wanted = ours.part(&office.memory.origin).put_in(&state);
    let Value::Map(fields) = wanted.operation(None) else {
        return Err(internal("an operation is no map"));
    };
    // What a tool is to copy. There are no rotation keys in a document that somebody publishes.
    let is_told =
        |name: &str| !matches!(name, "type" | "prev") && !(is_web && name == "rotationKeys");
    let fields = fields.into_iter().filter(|(name, _)| is_told(&name.0));
    let wanted = Value::Map(fields.collect());
    let (mut bytes, mut json) = (Vec::new(), Vec::new());
    if !wanted.encode(&mut bytes) {
        return Err(internal("what a DID is to say cannot be written"));
    }
    to_json(&bytes, &mut json).map_err(internal)?;
    Ok(with(200, JSON, json))
}

/// `com.atproto.identity.submitPlcOperation`: sends the operation that the old server
/// signed, and has the account active once the directory shows it.
///
/// A tool whose answer was lost sends the same one again. By then the server may have found
/// out by itself that it landed, so one that is in the DID is as good as sent.
pub(super) fn submit_plc_operation(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let operation = {
        let (_turn, body) = json(given)?;
        body.get("operation").cloned()
    };
    let address = office.memory.origin.as_str();
    let (auth, door) = at_the_door(&office.app(), auth)?;
    let did = auth.account.did.as_str();
    if did.starts_with("did:web:") {
        return Err(to_publish(office, auth, &door)?);
    }
    let operation = operation.ok_or_else(|| invalid("operation is required"))?;
    if is_active(&office.app(), did)? {
        return has_landed(office, did, &operation);
    }
    all_has_come(office, did, &door)?;
    let mut is_over = false;
    let end = settling(office, |s| {
        // The old server signed it on what the directory said just now, and not on an answer
        // of a minute ago, in which the one that it follows may be missing.
        s.ask_anew();
        s.carry_out(did, By::LetIn, &mut |now| {
            let app = office.app();
            // The owner may have said something else at the machine since.
            let (_, door) = at_the_door(&app, Some(auth)).map_err(|why| why.message.to_string())?;
            is_over = is_active(&app, did).map_err(|e| e.to_string())?;
            if is_over {
                return Ok(None);
            }
            let ours = Ours::of(app.store(), &auth.account, &door).map_err(|e| e.to_string())?;
            let state = plc::state_of(&operation).map_err(|e| e.to_string())?;
            let now = now
                .state
                .as_ref()
                .ok_or("the account's DID has been ended")?;
            ours.part(address).check(&state, now)?;
            Ok(Some(operation.clone()))
        })
    });
    let ending = match end.map_err(halted)? {
        End::Settled(ending) => ending,
        End::Nothing if is_over => return has_landed(office, did, &operation),
        End::Stays(why) => {
            let what = format_args!("its operation is on its way: {why}");
            note(office, &door, did, "way", what);
            return Err(Failure::new(503, "ServiceUnavailable", why).after(30));
        }
        End::Refused(why) => {
            return Err(invalid(format!("The PLC directory refuses it: {why}")));
        }
        End::Nothing | End::LetGo(_) => return Err(invalid("The operation was given up")),
    };
    if !matches!(ending.settled, Settled::Landed(_)) {
        let now = &ending.now.seen;
        return Err(invalid(told(did, &ending.operation, &ending.settled, now)));
    }
    say_it_is_here(office, did, &door, Some(ending.operation.signed.state()))?;
    Ok(nothing())
}

/// Whether an account is active here.
fn is_active(app: &App, did: &str) -> Result<bool, Error> {
    let store = app.store();
    let account = store.account(did)?.ok_or(Error::NoSuchAccount)?;
    Ok(store.account_status(&account)?.is_none())
}

/// The answer to an operation that is sent for an account which is active here: all is well
/// if its DID has it, and there is nothing that a tool may send besides.
fn has_landed(office: Office<'_>, did: &str, operation: &Value) -> Result<Response, Failure> {
    let now = settling(office, |s| {
        s.ask_anew();
        s.seen(did)
    });
    let is_there = now.map_err(halted)?.log.contains(operation);
    is_there.then(nothing).ok_or_else(not_for_a_move)
}

/// `com.atproto.server.activateAccount`: has the account active, if its DID says that it is
/// here.
pub(super) fn activate_account(
    office: Office<'_>,
    _: &Call,
    auth: Option<&Auth>,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let (auth, door, is_active) = {
        let app = office.app();
        let (auth, door) = at_the_door(&app, auth)?;
        let store = app.store();
        let account = store
            .account(&auth.account.did)?
            .ok_or(Error::NoSuchAccount)?;
        let is_active = store.account_status(&account)?.is_none();
        if !is_active && !has_repo(store, &account)? {
            return Err(no_repo());
        }
        (auth, door, is_active)
    };
    let did = auth.account.did.as_str();
    let mut state = None;
    if !is_active {
        let now = settling(office, |s| s.activate(did, &office.memory.origin));
        state = now.map_err(not_ready)?.state;
    }
    say_it_is_here(office, did, &door, state.as_ref())?;
    Ok(nothing())
}

/// The refusal of an account whose repo has not come.
fn no_repo() -> Failure {
    invalid("Bring the repo first: com.atproto.repo.importRepo")
}

/// Refuses an account whose repo has not come, or that has records with blobs that have not,
/// unless its owner lets it go without those.
fn all_has_come(office: Office<'_>, did: &str, door: &Door) -> Result<(), Failure> {
    let account = {
        let app = office.app();
        let account = app.store().account(did)?.ok_or(Error::NoSuchAccount)?;
        if !has_repo(app.store(), &account)? {
            return Err(no_repo());
        }
        account
    };
    if door.terms.leave_missing_blobs {
        return Ok(());
    }
    let missing = missing_blobs(office, &account)?;
    if missing > 0 {
        return Err(invalid(format!(
            "{missing} blobs that its records name have not come: \
             com.atproto.repo.listMissingBlobs says which. To go without them: solarpds let-in \
             <store> {did} --hostname <name> --leave-missing-blobs"
        )));
    }
    Ok(())
}

/// What is said of an operation for a DID that has none: which document its owner is to
/// publish, and where.
fn to_publish(office: Office<'_>, auth: &Auth, door: &Door) -> Result<Failure, Failure> {
    let did = auth.account.did.as_str();
    let now = seen(office, did).map_err(halted)?;
    let present = Value::decode(&now.seen.document).map_err(internal)?;
    let ours = Ours::of(office.app().store(), &auth.account, door)?;
    let wanted = ours
        .part(&office.memory.origin)
        .document(did, Some(&present));
    let (at, document) = wanted.ok_or_else(|| internal("a document cannot be written"))?;
    Ok(invalid(format!(
        "{did} has no operations. Publish this at {at}, then ask for \
         com.atproto.server.activateAccount: {document}"
    )))
}

/// Writes down that an account is active here, and what its owner has to see to.
fn say_it_is_here(
    office: Office<'_>,
    did: &str,
    door: &Door,
    state: Option<&State>,
) -> Result<(), Failure> {
    let app = office.app();
    if !app.doors.is_news(&door.id, "active") {
        return Ok(());
    }
    let what = format_args!("the account is active here. {LEFT_THERE}");
    write_down(door, did, what);
    for line in left_to_do(
        app.store(),
        "<store>",
        did,
        state,
        &door.terms.recovery_keys,
    )? {
        write_down(door, did, format_args!("SEE TO THIS: {line}"));
    }
    Ok(())
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#[path = "coming_tests.rs"]
mod tests;
