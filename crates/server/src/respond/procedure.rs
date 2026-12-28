//! What a signed-in account can ask: signing in and out, writes to its
//! repo, blob uploads, its preferences for the app, and which app passwords
//! there are.
//!
//! An account signs in with an app password, and is given two tokens, as
//! the reference implementation gives them: an access token for two hours
//! and a refresh token for ninety days, both JSON Web Tokens signed with a
//! secret only this server knows. Revoking the app password ends at once
//! every session opened with it, the access tokens' as well.
//! How a token is checked, and what it lets its bearer do, is in
//! [`super::auth`].

use super::auth::{Auth, Credentials, Grant, Needs, OAUTH_SESSION, auth_failure, blob_type};
use super::budget::{To, repo_points};
use super::media::kept_as;
use super::{
    App, Failure, Handled, JSON, Params, Response, field, internal, invalid, log, named,
    went_wrong, with,
};
use crate::age::{self, DECLARED_AGE, Day, PERSONAL_DETAILS};
use crate::moving;
use crate::oauth::sets::host;
use crate::oauth::{random, unix_micros, unix_secs};
use solarpds_drisl::{Cid, Key, Value, from_json, json_string, to_json};
use solarpds_fetch::clock::TOLERATED;
use solarpds_lexicon::Checked;
use solarpds_oauth::scope::Action;
use solarpds_repo::{datetime, token};
use solarpds_store::{
    Account, AppPassword, BlobAdded, BlobDifference, BlobError, Expect, Intake, PasswordShape,
    RecordWrite, Upload, WriteError, password_shape,
};
use solarpds_syntax::{AtIdentifier, Nsid, RecordKey, Tid};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long an access token lasts: two hours.
const ACCESS_SECS: u64 = 2 * 60 * 60;
/// How long a refresh token lasts: ninety days.
pub(crate) const REFRESH_SECS: u64 = 90 * 24 * 60 * 60;
/// How long a used refresh token stays good, for a second request that
/// raced the first: two hours.
const GRACE_SECS: u64 = 2 * 60 * 60;

/// The largest JSON body of a write, in bytes: the reference's bound, for the
/// public repo and for one in a space. Preferences may be as large, where the
/// reference stops at 300 KiB.
pub(crate) const MAX_WRITE_BODY: usize = 1_000_000;
/// The largest JSON body of anything else.
pub(crate) const MAX_SMALL_BODY: usize = 64 * 1024;

/// Reading the preferences kept for the Bluesky app.
pub(crate) const GET_PREFERENCES: &str = "app.bsky.actor.getPreferences";
/// Replacing them.
pub(crate) const PUT_PREFERENCES: &str = "app.bsky.actor.putPreferences";

/// The app passwords that the account has.
pub(crate) const LIST_APP_PASSWORDS: &str = "com.atproto.server.listAppPasswords";
/// Taking one away.
pub(crate) const REVOKE_APP_PASSWORD: &str = "com.atproto.server.revokeAppPassword";

/// What a procedure's body is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    /// JSON, of at most this many bytes.
    Json(usize),
    /// A blob's bytes, streamed into the store.
    Blob,
}

/// The procedures this server answers, with what each takes and needs. One
/// that needs an access token has a line in [`Auth::may_ask`] too, to say
/// what an app signed in with OAuth needs for it.
pub(crate) const PROCEDURES: [(&str, Takes, Needs); 10] = [
    (
        "com.atproto.server.createSession",
        Takes::Json(MAX_SMALL_BODY),
        Needs::Nothing,
    ),
    (
        "com.atproto.server.refreshSession",
        Takes::Json(MAX_SMALL_BODY),
        Needs::Refresh,
    ),
    (
        "com.atproto.server.deleteSession",
        Takes::Json(MAX_SMALL_BODY),
        Needs::RefreshAnyAge,
    ),
    (
        "com.atproto.repo.createRecord",
        Takes::Json(MAX_WRITE_BODY),
        Needs::Access,
    ),
    (
        "com.atproto.repo.putRecord",
        Takes::Json(MAX_WRITE_BODY),
        Needs::Access,
    ),
    (
        "com.atproto.repo.deleteRecord",
        Takes::Json(MAX_WRITE_BODY),
        Needs::Access,
    ),
    (
        "com.atproto.repo.applyWrites",
        Takes::Json(MAX_WRITE_BODY),
        Needs::Access,
    ),
    (
        "com.atproto.repo.uploadBlob",
        Takes::Blob,
        Needs::AccessOrService,
    ),
    (PUT_PREFERENCES, Takes::Json(MAX_WRITE_BODY), Needs::Access),
    (
        REVOKE_APP_PASSWORD,
        Takes::Json(MAX_SMALL_BODY),
        Needs::Access,
    ),
];

/// What a procedure takes and needs, if this server answers it.
pub(crate) fn procedure(nsid: &str) -> Option<(Takes, Needs)> {
    PROCEDURES
        .iter()
        .find(|(name, ..)| *name == nsid)
        .map(|(_, takes, needs)| (*takes, *needs))
}

/// What answers a query that needs an access token.
type SignedIn = fn(&App, &Auth, &Params<'_>) -> Handled;

/// The queries that need an access token. Each has a line in
/// [`Auth::may_ask`], as above.
pub(crate) const SIGNED_IN: [(&str, SignedIn); 4] = [
    ("com.atproto.server.getSession", get_session),
    (GET_PREFERENCES, get_preferences),
    ("com.atproto.server.getServiceAuth", get_service_auth),
    (LIST_APP_PASSWORDS, list_app_passwords),
];

/// What answers a query that needs an access token, if this server does.
pub(crate) fn signed_in_query(nsid: &str) -> Option<SignedIn> {
    SIGNED_IN
        .iter()
        .find(|(name, _)| *name == nsid)
        .map(|(_, query)| *query)
}

/// What a request's head says that a procedure needs, copied out of it so
/// that the body can be read after.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    /// The method's name.
    pub nsid: String,
    /// Who it says it is from.
    pub credentials: Credentials,
    /// The `Content-Type` header.
    pub content_type: Option<String>,
}

pub(crate) fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    match value.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

pub(crate) fn number(value: &Value, name: &str) -> Option<u64> {
    match value.get(name) {
        Some(Value::Int(n)) => u64::try_from(*n).ok(),
        _ => None,
    }
}

/// A token pair for a session, and the refresh token kept.
fn tokens(
    app: &App,
    account: &Account,
    (app_password, token_key): (&str, &str),
    privileged: bool,
    refresh_id: &str,
) -> Result<(String, String, u64), Failure> {
    let now = unix_secs();
    let scope = if privileged {
        "com.atproto.appPassPrivileged"
    } else {
        "com.atproto.appPass"
    };
    let mut access = Vec::new();
    access.push(b'{');
    field(&mut access, "scope", scope);
    access.push(b',');
    field(&mut access, "sub", &account.did);
    access.push(b',');
    field(&mut access, "aud", &app.did);
    access.push(b',');
    field(&mut access, "app", app_password);
    access.push(b',');
    field(&mut access, "appKey", token_key);
    access.extend_from_slice(format!(",\"iat\":{now},\"exp\":{}}}", now + ACCESS_SECS).as_bytes());
    let mut refresh = Vec::new();
    refresh.push(b'{');
    field(&mut refresh, "scope", "com.atproto.refresh");
    refresh.push(b',');
    field(&mut refresh, "sub", &account.did);
    refresh.push(b',');
    field(&mut refresh, "aud", &app.did);
    refresh.push(b',');
    field(&mut refresh, "jti", refresh_id);
    refresh
        .extend_from_slice(format!(",\"iat\":{now},\"exp\":{}}}", now + REFRESH_SECS).as_bytes());
    let access = token::sign("at+jwt", &access, &app.secret)
        .ok_or_else(|| internal("a token could not be signed"))?;
    let refresh = token::sign("refresh+jwt", &refresh, &app.secret)
        .ok_or_else(|| internal("a token could not be signed"))?;
    Ok((access, refresh, now + REFRESH_SECS))
}

/// A new refresh token's id: 32 random bytes.
pub(crate) fn new_token_id() -> Result<String, Failure> {
    Ok(token::base64url(&random::<32>().map_err(internal)?))
}

/// Whether a DID's document says that its account is at this server.
fn is_at_us(app: &App, document: &[u8], did: &str) -> bool {
    let document = Value::decode(document).ok();
    let host = document.as_ref().and_then(|it| host(it, did));
    host.zip(app.did.strip_prefix("did:web:"))
        .is_some_and(|(host, ours)| host.eq_ignore_ascii_case(ours))
}

/// The answer to signing in or refreshing: the tokens and who it is.
///
/// The document of the account's DID goes with it only if it names this server. The
/// reference's client asks whichever server that names from then on, and that is the old
/// one until an account that comes here is active.
pub(crate) fn session_answer(
    app: &App,
    account: &Account,
    access: Option<(&str, &str)>,
) -> Handled {
    let mut body = Vec::with_capacity(1024);
    body.push(b'{');
    if let Some((access, refresh)) = access {
        field(&mut body, "accessJwt", access);
        body.push(b',');
        field(&mut body, "refreshJwt", refresh);
        body.push(b',');
    }
    field(
        &mut body,
        "handle",
        account.handle.as_deref().unwrap_or("handle.invalid"),
    );
    body.push(b',');
    field(&mut body, "did", &account.did);
    if let Some(doc) = app.store.did_doc(account)?
        && is_at_us(app, &doc, &account.did)
    {
        body.extend_from_slice(b",\"didDoc\":");
        to_json(&doc, &mut body).map_err(internal)?;
    }
    // A deactivated account may still sign in, as in the reference: a
    // client moving it, or moving it back, needs a session.
    match app.store.account_status(account)? {
        None => body.extend_from_slice(b",\"active\":true}"),
        Some(status) => {
            body.extend_from_slice(b",\"active\":false,");
            field(&mut body, "status", &status);
            body.push(b'}');
        }
    }
    Ok(with(200, JSON, body))
}

/// The answer to a procedure that has nothing to say: no body, and so no
/// content type, as the reference sends it. A client would try to read an
/// empty body labelled JSON, and fail.
pub(crate) fn nothing() -> Response {
    Response {
        status: 200,
        headers: vec![("access-control-allow-origin", "*".into())],
        body: super::Body::Bytes(Vec::new()),
    }
}

fn micros(secs: u64) -> u64 {
    secs.saturating_mul(1_000_000)
}

/// Reads a body that has to be a JSON object.
pub(crate) fn json_body(body: &[u8]) -> Result<Value, Failure> {
    let value = from_json(body).map_err(|e| invalid(format!("the body is not valid JSON: {e}")))?;
    if !matches!(value, Value::Map(_)) {
        return Err(invalid("the body must be a JSON object"));
    }
    Ok(value)
}

/// Held by whoever has a body that was read: see [`read_then`].
static READING: Mutex<()> = Mutex::new(());

/// The turn of whoever reads a body, for as long as they have what was read.
pub(crate) fn turn_to_read() -> MutexGuard<'static, ()> {
    READING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads a body that has to be a JSON object, and then takes the store by
/// `take`.
///
/// With the store free, since a megabyte of JSON takes a small board half a second
/// or more, and whoever only reads has no need to wait for that. But one body at
/// a time: in lists in lists it takes some thirty times its size in memory until
/// it is written. So whoever gets a turn here keeps it until they have let go of
/// the body, and of the store before that.
pub(crate) fn read_then<S>(
    body: &[u8],
    take: impl FnOnce() -> S,
) -> (MutexGuard<'static, ()>, Result<Value, Failure>, S) {
    let turn = turn_to_read();
    let body = json_body(body);
    (turn, body, take())
}

/// A body that has been read, and how long it was. What is put right in it is put
/// right where it is: a copy would take as much memory once more.
pub(crate) type Sent<'b> = (&'b mut Result<Value, Failure>, usize);

/// Answers a procedure whose body is JSON.
pub(crate) fn answer_json(app: &App, call: &Call, auth: Option<&Auth>, sent: Sent<'_>) -> Response {
    let (body, bytes) = sent;
    let body = body.as_mut().map_err(|failure| failure.clone());
    // The store was let go of while the body came in.
    let there = auth.map_or(Ok(()), |auth| auth.still_there(app));
    let answered = there.and_then(|()| match (call.nsid.as_str(), auth) {
        ("com.atproto.server.createSession", _) => create_session(app, body?),
        ("com.atproto.server.refreshSession", Some(auth)) => refresh_session(app, auth),
        ("com.atproto.server.deleteSession", Some(auth)) => delete_session(app, auth),
        (PUT_PREFERENCES, Some(auth)) => put_preferences(app, auth, body?),
        (REVOKE_APP_PASSWORD, Some(auth)) => revoke_app_password(app, auth, body?),
        (_, Some(auth)) => counted(app, call, auth, body?, bytes),
        _ => Err(auth_failure(401, "AuthMissing", "Authentication Required")),
    });
    answered.unwrap_or_else(|failure| {
        // A write the store refused because writes closed while it came
        // in: told when to come back, as one turned away at its head is.
        if failure.may_be_closed()
            && let Some(refused) = super::writes_closed(app, &call.nsid)
        {
            return refused;
        }
        super::failed(&failure)
    })
}

fn create_session(app: &App, body: &Value) -> Handled {
    let identifier = text(body, "identifier").ok_or_else(|| invalid("identifier is required"))?;
    let password = text(body, "password").ok_or_else(|| invalid("password is required"))?;
    // The account password is for this server's own page. Someone who gives
    // it to an app is told so by its shape, before it is looked at: the
    // answer is the same whether it is right or not, and whoever it is for.
    let refused = || {
        let message = match password_shape(password) {
            Some(PasswordShape::Account) => {
                "Sign in here with an app password, not the account password"
            }
            _ => "Invalid identifier or password",
        };
        auth_failure(401, "AuthenticationRequired", message)
    };
    let account = match AtIdentifier::new(identifier) {
        Ok(AtIdentifier::Did(did)) => app.store.account(did.as_str())?,
        Ok(AtIdentifier::Handle(handle)) => app.store.account_by_handle(handle.as_str())?,
        Err(_) => None,
    }
    .ok_or_else(refused)?;
    // The pass of a door. It opens nothing unless the owner has opened one, and a wrong
    // one is refused as any password is: a tool tries its own before there is an account.
    if password_shape(password) == Some(PasswordShape::MovePass) {
        let door = moving::sign_in(app, &account.did, password)?.ok_or_else(refused)?;
        let (access, refresh) = moving::tokens(app, &account.did, &door)?;
        return session_answer(app, &account, Some((&access, &refresh)));
    }
    let found = app
        .store
        .check_app_password(&account, password)?
        .ok_or_else(refused)?;
    let id = new_token_id()?;
    let (access, refresh, expires) = tokens(
        app,
        &account,
        (&found.name, &found.token_key),
        found.privileged,
        &id,
    )?;
    let now = unix_secs();
    app.store
        .keep_refresh_token(&id, &account, &found.name, micros(expires), micros(now))?;
    session_answer(app, &account, Some((&access, &refresh)))
}

fn refresh_session(app: &App, auth: &Auth) -> Handled {
    let id = match &auth.grant {
        Grant::Refresh { id } => id,
        Grant::Moving { .. } => {
            let door = moving::door(app, auth)?.ok_or_else(moving::not_for_a_move)?;
            let (access, refresh) = moving::tokens(app, &auth.account.did, &door)?;
            return session_answer(app, &auth.account, Some((&access, &refresh)));
        }
        Grant::AppPassword { .. } | Grant::Oauth { .. } => {
            return Err(internal("a refresh without its token"));
        }
    };
    let candidate = new_token_id()?;
    let now = unix_secs();
    let refreshed = app
        .store
        .use_refresh_token(
            id,
            &candidate,
            micros(now),
            micros(GRACE_SECS),
            micros(now + REFRESH_SECS),
        )?
        .ok_or_else(|| auth_failure(400, "ExpiredToken", "Token has been revoked"))?;
    let privileged = app
        .store
        .app_passwords(&refreshed.account)?
        .iter()
        .any(|p| p.name == refreshed.app_password && p.privileged);
    let (access, refresh, _) = tokens(
        app,
        &refreshed.account,
        (&refreshed.app_password, &refreshed.token_key),
        privileged,
        &refreshed.next_id,
    )?;
    session_answer(app, &refreshed.account, Some((&access, &refresh)))
}

/// Signs out. A session of a move has nothing here to be ended but its door, which is the
/// owner's to close: a tool signs out between one part of a move and the next.
fn delete_session(app: &App, auth: &Auth) -> Handled {
    match &auth.grant {
        Grant::Refresh { id } => {
            app.store.revoke_refresh_token(id)?;
        }
        Grant::Moving { .. } | Grant::AppPassword { .. } | Grant::Oauth { .. } => {}
    }
    Ok(nothing())
}

fn get_session(app: &App, auth: &Auth, _: &Params<'_>) -> Handled {
    session_answer(app, &auth.account, None)
}

/// The account's app passwords, newest first. The passwords themselves are not here to be
/// told.
fn list_app_passwords(app: &App, auth: &Auth, _: &Params<'_>) -> Handled {
    let mut body = b"{\"passwords\":[".to_vec();
    for one in app.store.app_passwords(&auth.account)?.iter().rev() {
        body.extend_from_slice(if body.ends_with(b"[") { b"{" } else { b",{" });
        field(&mut body, "name", &one.name);
        body.push(b',');
        field(&mut body, "createdAt", &datetime(one.created));
        body.extend_from_slice(format!(",\"privileged\":{}}}", one.privileged).as_bytes());
    }
    body.extend_from_slice(b"]}");
    Ok(with(200, JSON, body))
}

/// Takes an app password away, and with it every session that it opened, that of whoever
/// asks among them if it is theirs. The answer is the same if there is none by that name.
fn revoke_app_password(app: &App, auth: &Auth, body: &Value) -> Handled {
    let name = text(body, "name").ok_or_else(|| invalid("name is required"))?;
    let all = app.store.app_passwords(&auth.account)?;
    if app.store.revoke_app_password(&auth.account, name)? {
        log(format_args!("{}", noted(name, auth, &all)));
    }
    Ok(nothing())
}

/// What the log is told of an app password that another one revoked. Any of them can do that
/// to any other, so whoever runs the server can see here which did: it may be in the wrong
/// hands.
fn noted(name: &str, auth: &Auth, all: &[AppPassword]) -> String {
    let is_theirs =
        |key: &str| matches!(&auth.grant, Grant::AppPassword { key: own, .. } if own == key);
    let by = all.iter().find(|one| is_theirs(&one.token_key));
    let by = by.map_or("", |one| &one.name);
    let did = &auth.account.did;
    format!("the app password called {name:?} of {did} was revoked by an app that has {by:?}")
}

/// Whether a preference's kind is the app's, as the reference has it:
/// `app.bsky` or under it.
fn app_preference(kind: &str) -> bool {
    kind == "app.bsky" || kind.starts_with("app.bsky.")
}

/// Whether a preference is of a kind that no session here may set: the birth
/// date, and the age that is worked out from it.
fn not_for_a_session(kind: &str) -> bool {
    kind == PERSONAL_DETAILS || kind == DECLARED_AGE
}

/// The preferences kept, as a list.
fn preference_list(kept: Option<&[u8]>) -> Result<Vec<Value>, Failure> {
    let Some(bytes) = kept else {
        return Ok(Vec::new());
    };
    match Value::decode(bytes).map_err(internal)? {
        Value::Array(items) => Ok(items),
        _ => Err(internal("the preferences kept are not a list")),
    }
}

fn get_preferences(app: &App, auth: &Auth, _: &Params<'_>) -> Handled {
    let kept = preference_list(app.store.preferences(&auth.account)?.as_deref())?;
    // How old they are today, by this machine's clock as in the reference. The
    // store's own time never goes back, and after a clock that was once far
    // ahead a child would be over 18 for good.
    let declared = age::declared(&kept, Day::at(unix_micros()));
    // The app's own, short of the birth date.
    let shown = kept
        .into_iter()
        .filter(|p| text(p, "$type").is_some_and(|t| app_preference(t) && !not_for_a_session(t)))
        .chain(declared)
        .collect();
    let mut bytes = Vec::new();
    if !Value::Array(shown).encode(&mut bytes) {
        return Err(internal("the preferences kept cannot be written"));
    }
    let mut body = b"{\"preferences\":".to_vec();
    to_json(&bytes, &mut body).map_err(internal)?;
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// Methods a service token may never be made for: account management, which
/// is asked of this server directly. The reference's list.
pub(crate) const PROTECTED_METHODS: [&str; 16] = [
    "com.atproto.admin.sendEmail",
    "com.atproto.identity.requestPlcOperationSignature",
    "com.atproto.identity.signPlcOperation",
    "com.atproto.identity.updateHandle",
    "com.atproto.server.activateAccount",
    "com.atproto.server.confirmEmail",
    "com.atproto.server.createAppPassword",
    "com.atproto.server.deactivateAccount",
    "com.atproto.server.getAccountInviteCodes",
    "com.atproto.server.getSession",
    "com.atproto.server.listAppPasswords",
    "com.atproto.server.requestAccountDelete",
    "com.atproto.server.requestEmailConfirmation",
    "com.atproto.server.requestEmailUpdate",
    "com.atproto.server.revokeAppPassword",
    "com.atproto.server.updateEmail",
];

/// What one server tells another of a space, in an account's name: that the
/// account wrote there, that a credential is good no longer, that something in
/// a space changed. This server says these itself when they are so, and an app
/// that could say them would be believed.
const BETWEEN_SERVERS: [&str; 3] = [
    "com.atproto.space.notifyRepoUpdate",
    "com.atproto.space.notifyCredentialsRevoked",
    "com.atproto.space.notifySpaceUpdate",
];

/// Whether no service token may be made for a method. Compared without
/// regard to case, as the reference compares: a service may well read
/// `COM.ATPROTO...` as `com.atproto...`.
pub(crate) fn protected_method(lxm: &str) -> bool {
    PROTECTED_METHODS
        .iter()
        .chain(&BETWEEN_SERVERS)
        .any(|m| m.eq_ignore_ascii_case(lxm))
}

/// Whether a method needs a privileged app password, as direct messages do.
/// Compared without regard to case, as above.
pub(crate) fn privileged_method(lxm: &str) -> bool {
    let lxm = lxm.to_ascii_lowercase();
    lxm.starts_with("chat.bsky.")
}

/// Whether a method makes an account at another server, for a token that says whose it is
/// to be. With one the account can be had there, so none is made for an app, and one for a
/// tool that moves the account only through a door out. Compared without regard to case, as
/// above.
fn makes_an_account(lxm: &str) -> bool {
    lxm.eq_ignore_ascii_case("com.atproto.server.createAccount")
}

/// A service token, signed with the account's own key, for another service
/// to accept as the account: the video service, a feed, the AppView.
fn get_service_auth(app: &App, auth: &Auth, params: &Params<'_>) -> Handled {
    let aud = params.required("aud")?;
    let (did, service) = match aud.split_once('#') {
        Some((did, service)) => (did, Some(service)),
        None => (aud.as_ref(), None),
    };
    let service_ok = service.is_none_or(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
    });
    if solarpds_syntax::Did::new(did).is_err() || !service_ok {
        return Err(invalid(
            "aud must be a valid atproto DID or did#serviceId reference",
        ));
    }
    let lxm = params.optional("lxm")?;
    if let Some(lxm) = &lxm {
        Nsid::new(lxm).map_err(|_| invalid("lxm must be a valid NSID"))?;
        if protected_method(lxm) {
            return Err(invalid(format!(
                "cannot request a service auth token for the following protected method: {lxm}"
            )));
        }
        if auth.moving().is_none() && makes_an_account(lxm) {
            return Err(invalid(
                "No session gets a token that makes the account at another server. It goes there \
                 with `solarpds move-out`, or through `solarpds let-out`, at the machine this \
                 server runs on.",
            ));
        }
        if auth.moving().is_none() && auth.lacks_privilege(lxm) {
            return Err(invalid(format!(
                "insufficient access to request a service auth token for the following method: {lxm}"
            )));
        }
    } else if auth.lacks_privilege_at(did) {
        return Err(invalid(format!(
            "insufficient access to request a service auth token for every method of {did}"
        )));
    }
    if auth.moving().is_none() {
        moving::not_leaving(app, &auth.account)?;
        auth.may_call(&aud, lxm.as_deref().unwrap_or("*"))?;
    }
    let now = unix_secs();
    let exp = match params.optional("exp")? {
        None => now + 60,
        Some(text) => {
            let exp: u64 = text
                .parse()
                .ok()
                .filter(|_| text.len() <= 12 && text.bytes().all(|b| b.is_ascii_digit()))
                .ok_or_else(|| invalid("exp must be a whole number"))?;
            let bad = |message: &'static str| named("BadExpiration", message.into());
            if exp < now {
                return Err(bad("expiration is in past"));
            }
            if exp - now > 3600 {
                return Err(bad(
                    "cannot request a token with an expiration more than an hour in the future",
                ));
            }
            if lxm.is_none() && exp - now > 60 {
                return Err(bad(
                    "cannot request a method-less token with an expiration more than a minute in the future",
                ));
            }
            exp
        }
    };
    if auth.moving().is_some() {
        moving::may_have_token(app, auth, &aud, lxm.as_deref(), exp)?;
    }
    let jti: String = new_token_id()?.chars().take(32).collect();
    let mut claims = format!("{{\"iat\":{now},").into_bytes();
    field(&mut claims, "iss", &auth.account.did);
    claims.push(b',');
    field(&mut claims, "aud", &aud);
    claims.extend_from_slice(format!(",\"exp\":{exp}").as_bytes());
    if let Some(lxm) = &lxm {
        claims.push(b',');
        field(&mut claims, "lxm", lxm);
    }
    claims.push(b',');
    field(&mut claims, "jti", &jti);
    // A token for this server itself, such as an upload's from the video
    // service, names the app password whose session asked for it, or the
    // OAuth session, so that ending that ends it too. Other services are
    // not told.
    if aud.as_ref() == app.did.as_str() {
        match &auth.grant {
            Grant::AppPassword { key, .. } => {
                claims.push(b',');
                field(&mut claims, "appKey", key);
            }
            Grant::Oauth { session, .. } => {
                claims.push(b',');
                field(&mut claims, OAUTH_SESSION, &session.to_string());
            }
            // The one goes to no server, and the other to none but the new one.
            Grant::Refresh { .. } | Grant::Moving { .. } => {}
        }
    }
    claims.push(b'}');
    let token = app
        .store
        .sign_service_token(&auth.account, &claims)?
        .ok_or_else(|| internal("the store holds no key for a signed-in account"))?;
    let mut body = b"{".to_vec();
    field(&mut body, "token", &token);
    body.push(b'}');
    Ok(with(200, JSON, body))
}

fn put_preferences(app: &App, auth: &Auth, body: &Value) -> Handled {
    let Some(Value::Array(items)) = body.get("preferences") else {
        return Err(invalid("preferences must be an array"));
    };
    // Each is an object naming its kind, as the lexicon has it, one of the
    // app's. What is in each is the app's business.
    let mut kinds = Vec::with_capacity(items.len());
    for item in items {
        kinds.push(
            text(item, "$type")
                .filter(|t| !t.is_empty())
                .ok_or_else(|| invalid("Preference is missing a $type"))?,
        );
    }
    if !kinds.iter().all(|kind| app_preference(kind)) {
        return Err(invalid(
            "Some preferences are not in the app.bsky namespace",
        ));
    }
    // A tool that moves the account here brings all that its old server has.
    let is_brought = auth.moving().is_some();
    if kinds.contains(&PERSONAL_DETAILS) && !is_brought {
        return Err(invalid(format!(
            "Do not have authorization to set preferences: {PERSONAL_DETAILS}"
        )));
    }
    // The new list replaces what a session here may set. What it may not,
    // the birth date, an age that came from another server and anything kept
    // from before that is not the app's, stays as it was. An app gives back
    // the age it was given, which is not kept. One that is brought takes the place of
    // the one here, and if none comes that one stays: the old server may show it to
    // no tool.
    //
    // The command line may have ended the session since, as in [`write`].
    auth.still_there(app)?;
    let change = |kept: Option<&[u8]>| {
        let mut kept = preference_list(kept)?;
        kept.retain(|p| {
            text(p, "$type").is_none_or(|t| {
                !app_preference(t) || (not_for_a_session(t) && !(is_brought && kinds.contains(&t)))
            })
        });
        kept.extend(
            items
                .iter()
                .filter(|p| is_brought || text(p, "$type") != Some(DECLARED_AGE))
                .cloned(),
        );
        let mut bytes = Vec::new();
        if !Value::Array(kept).encode(&mut bytes) {
            return Err(invalid("a preference holds a link that is not a CID"));
        }
        Ok(bytes)
    };
    if is_brought {
        let all = change(app.store.preferences(&auth.account)?.as_deref())?;
        app.store.bring_preferences(&auth.account, &all)?;
    } else {
        app.store.change_preferences(&auth.account, |kept| {
            // Once more, in the transaction of the change: an account that left while this
            // waited for the store has everybody signed out, and what they save is lost.
            auth.still_there(app)?;
            change(kept)
        })?;
    }
    Ok(nothing())
}

/// The account a write names as its repo, which must be the one signed in.
pub(crate) fn writing_to(auth: &Auth, body: &Value) -> Result<(), Failure> {
    let repo = text(body, "repo").ok_or_else(|| invalid("repo is required"))?;
    let theirs = match AtIdentifier::new(repo) {
        Ok(AtIdentifier::Did(did)) => did.as_str() == auth.account.did,
        // Handles are not case-sensitive: signing in by one in capitals works,
        // and so does naming the repo by it.
        Ok(AtIdentifier::Handle(handle)) => auth
            .account
            .handle
            .as_deref()
            .is_some_and(|ours| ours.eq_ignore_ascii_case(handle.as_str())),
        Err(_) => return Err(invalid("repo must be a valid handle or DID")),
    };
    if !theirs {
        return Err(auth_failure(
            403,
            "InvalidToken",
            "Signed in as another account",
        ));
    }
    Ok(())
}

/// The CID a field names, if it is there and not `null`.
pub(crate) fn cid_field(body: &Value, name: &str) -> Result<Option<Cid>, Failure> {
    match body.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Text(text)) => Cid::parse(text)
            .map(Some)
            .map_err(|_| invalid(format!("{name} must be a CID"))),
        Some(_) => Err(invalid(format!("{name} must be a CID"))),
    }
}

/// The collection a write names, which it must.
pub(crate) fn collection_field(value: &Value) -> Result<String, Failure> {
    let collection = text(value, "collection").ok_or_else(|| invalid("collection is required"))?;
    Nsid::new(collection).map_err(|_| invalid("collection must be a valid NSID"))?;
    Ok(collection.to_owned())
}

/// The record key a write names, which it may have to.
pub(crate) fn rkey_field(value: &Value, required: bool) -> Result<Option<String>, Failure> {
    match text(value, "rkey") {
        Some(rkey) => {
            RecordKey::new(rkey).map_err(|_| invalid("rkey must be a valid record key"))?;
            Ok(Some(rkey.to_owned()))
        }
        None if required => Err(invalid("rkey is required")),
        None => Ok(None),
    }
}

/// Whether records are checked against their lexicons, as the body says.
pub(crate) fn validate_field(body: &Value) -> Result<Option<bool>, Failure> {
    match body.get("validate") {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(invalid("validate must be a boolean")),
    }
}

/// Gives each record that a write brings its collection for its `$type` if it
/// has none, as the reference does.
pub(crate) fn give_types(body: &mut Value) {
    give_type(body, "record");
    if let Some(Value::Array(writes)) = body.get_mut("writes") {
        for write in writes {
            give_type(write, "value");
        }
    }
}

fn give_type(holder: &mut Value, name: &str) {
    let Some(collection) = text(holder, "collection").map(str::to_owned) else {
        return;
    };
    if let Some(Value::Map(record)) = holder.get_mut(name)
        && record.get("$type").is_none()
    {
        record.insert(Key("$type".to_owned()), Value::Text(collection));
    }
}

/// A record as given in JSON, prepared as the reference prepares one: refused
/// if its `$type`, which [`give_types`] has given it if it had none, is not its
/// collection; checked as the data model requires; checked against its lexicon
/// unless `validate` is false; and encoded. With the encoding comes what
/// the lexicon check found, `valid` or `unknown`, or nothing if there was
/// none. A type no lexicon here describes is `unknown`, and refused if
/// `validate` is true.
pub(crate) fn record_field(
    app: &App,
    value: &Value,
    name: &str,
    (collection, rkey): (&str, &str),
    validate: Option<bool>,
) -> Result<(Vec<u8>, Option<&'static str>), Failure> {
    let record = match value.get(name) {
        None => return Err(invalid(format!("{name} is required"))),
        Some(record @ Value::Map(map)) => match map.get("$type") {
            Some(Value::Text(t)) if t == collection => record,
            other => {
                let got = match other {
                    Some(Value::Text(t)) => t.as_str(),
                    _ => "something other than a string",
                };
                return Err(invalid(format!(
                    "Invalid $type: expected {collection}, got {got}"
                )));
            }
        },
        Some(_) => return Err(invalid(format!("{name} must be an object"))),
    };
    solarpds_repo::check_data(record).map_err(|e| invalid(format!("{name}: {e}")))?;
    let status = match validate {
        Some(false) => None,
        _ => match app
            .catalog
            .get_or_init(solarpds_lexicon::builtin)
            .validate_record(collection, rkey, record)
        {
            Ok(Checked::Valid) => Some("valid"),
            Ok(Checked::Unknown) if validate == Some(true) => {
                return Err(invalid(format!("Unknown lexicon type: {collection}")));
            }
            Ok(Checked::Unknown) => Some("unknown"),
            Err(e) => return Err(invalid(format!("Invalid {collection} record: {e}"))),
        },
    };
    let mut bytes = Vec::new();
    if !record.encode(&mut bytes) {
        return Err(invalid(format!("{name} holds a link that is not a CID")));
    }
    Ok((bytes, status))
}

/// The CID in a reference to a blob of the old kind, which is a map of `cid` and
/// `mimeType` and nothing else.
pub(crate) fn old_blob(value: &Value) -> Option<&str> {
    let (Some(Value::Text(cid)), Some(Value::Text(mime))) =
        (value.get("cid"), value.get("mimeType"))
    else {
        return None;
    };
    let is_all = matches!(value, Value::Map(map) if map.len() == 2);
    (is_all && !mime.is_empty() && solarpds_lexicon::formats::cid(cid)).then_some(cid)
}

/// Puts today's form in the place of a profile's picture or banner that `body`
/// names as they were in the network's first months. Profiles from then still have
/// it, and an app that changes the name in one sends the picture back as it found
/// it, which the lexicon has since come to refuse. The type and the size are those
/// of the blob here, since the next check holds the record against them.
fn mend_pictures(app: &App, auth: &Auth, body: &mut Value) -> Result<(), Failure> {
    let Some(record) = body.get_mut("record") else {
        return Ok(());
    };
    for name in ["avatar", "banner"] {
        let Some(picture) = record.get_mut(name) else {
            continue;
        };
        let Some(cid) = old_blob(picture).and_then(|cid| Cid::parse(cid).ok()) else {
            continue;
        };
        let held = app.store.blob_held(&auth.account, &cid)?;
        let (mime, size) = held.ok_or_else(|| write_failure(WriteError::BlobNotFound(0, cid)))?;
        let mut json = Vec::new();
        blob_json(&mut json, &cid, &mime, size.unsigned_abs());
        *picture = from_json(&json).map_err(internal)?;
    }
    Ok(())
}

/// What one write of a batch does, by its `$type`: in this file's word for
/// it, and in the word of the scopes.
fn action_of(write: &Value) -> Result<(&'static str, Action), Failure> {
    match text(write, "$type") {
        Some("com.atproto.repo.applyWrites#create") => Ok(("create", Action::Create)),
        Some("com.atproto.repo.applyWrites#update") => Ok(("update", Action::Update)),
        Some("com.atproto.repo.applyWrites#delete") => Ok(("delete", Action::Delete)),
        _ => Err(invalid(
            "each write must be a create, an update or a delete",
        )),
    }
}

/// One write as asked for, with what it owns.
struct Asked {
    action: &'static str,
    collection: String,
    rkey: String,
    record: Option<Vec<u8>>,
    /// What checking the record against its lexicon found, if it was.
    status: Option<&'static str>,
}

/// The last record key made, so that the next is always later: two made in
/// the same microsecond, as in one batch of writes, would otherwise be one.
static LAST_RKEY: std::sync::Mutex<Option<Tid>> = std::sync::Mutex::new(None);

/// This process's clock id, the low ten bits of each record key it makes,
/// chosen at random once, as the reference does: another process making
/// keys at the same microsecond, such as the command line's `write`, then
/// most likely makes different ones.
fn clock_id() -> u16 {
    static CLOCK_ID: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *CLOCK_ID.get_or_init(|| {
        // Without any it is 0, as it is for whoever asks for no other.
        u16::from_le_bytes(random().unwrap_or_default()) & 0x3ff
    })
}

/// The next record key at this time. One is not later than the last if that is ahead of
/// the clock by more than a clock is off: it was wrong then and has been put right, and
/// every key would be from then until the server is started again.
fn rkey_after(last: Option<Tid>, now_micros: u64) -> Option<Tid> {
    let borne = Duration::from_micros(now_micros).saturating_add(TOLERATED);
    let last = last.filter(|last| Duration::from_micros(last.timestamp_micros()) <= borne);
    Tid::next(last, now_micros, clock_id())
}

/// A record key nobody has: one later than the last this made.
pub(crate) fn next_rkey() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let mut last = LAST_RKEY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let next = rkey_after(*last, now);
    if next.is_some() {
        *last = next;
    }
    next.map(|t| t.to_string()).unwrap_or_default()
}

/// A write to a deactivated account, refused as the reference refuses it:
/// when it looks the account up, before the records are looked at, as an
/// authentication failure.
pub(crate) fn deactivated() -> Failure {
    Failure::new(401, "AccountDeactivated", "Account is deactivated")
}

/// Writes to the account's public repo, and takes what that costs, `bytes` long
/// as it was sent, off what the account may write in an hour. The answer says
/// what is left, whatever else it says.
fn counted(app: &App, call: &Call, auth: &Auth, body: &mut Value, bytes: usize) -> Handled {
    let points = repo_points(&call.nsid, body);
    let left = app.budget.spend(&auth.account, To::Repo, points, bytes)?;
    left.on(write(app, call, auth, body))
}

fn write(app: &App, call: &Call, auth: &Auth, body: &mut Value) -> Handled {
    give_types(body);
    writing_to(auth, body)?;
    if app.store.account_status(&auth.account)?.is_some() {
        return Err(deactivated());
    }
    let mut expect = Expect {
        commit: cid_field(body, "swapCommit")?,
        ..Expect::default()
    };
    let validate = validate_field(body)?;
    let mut asked = Vec::new();
    let single = call.nsid != "com.atproto.repo.applyWrites";
    match call.nsid.as_str() {
        "com.atproto.repo.createRecord" => {
            let collection = collection_field(body)?;
            auth.may_write(Action::Create, &collection)?;
            let rkey = rkey_field(body, false)?.unwrap_or_else(next_rkey);
            let (record, status) =
                record_field(app, body, "record", (&collection, &rkey), validate)?;
            // As the reference has it: of one like, repost, follow or block sent twice, or
            // by two devices, one is left, so that taking it back takes it back. Being let
            // make one is enough for that. An app that wants nothing checked gets both.
            expect.is_only_one = validate != Some(false);
            asked.push(Asked {
                action: "create",
                collection,
                rkey,
                record: Some(record),
                status,
            });
        }
        "com.atproto.repo.putRecord" => {
            let collection = collection_field(body)?;
            // Both, whichever it turns out to be, as the reference has it.
            auth.may_write(Action::Create, &collection)?;
            auth.may_write(Action::Update, &collection)?;
            let rkey = rkey_field(body, true)?.unwrap_or_default();
            // Whether it creates or replaces depends on what is there now.
            let exists = app
                .store
                .record(&auth.account, &collection, &rkey)?
                .is_some();
            if body.get("swapRecord").is_some() {
                expect.records.push((0, cid_field(body, "swapRecord")?));
            }
            if exists && collection == "app.bsky.actor.profile" {
                mend_pictures(app, auth, body)?;
            }
            let (record, status) =
                record_field(app, body, "record", (&collection, &rkey), validate)?;
            asked.push(Asked {
                action: if exists { "update" } else { "create" },
                collection,
                rkey,
                record: Some(record),
                status,
            });
        }
        "com.atproto.repo.deleteRecord" => {
            let collection = collection_field(body)?;
            auth.may_write(Action::Delete, &collection)?;
            let rkey = rkey_field(body, true)?.unwrap_or_default();
            if let Some(cid) = cid_field(body, "swapRecord")? {
                expect.records.push((0, Some(cid)));
            }
            // Deleting what is not there changes nothing, as the reference
            // has it.
            if app
                .store
                .record(&auth.account, &collection, &rkey)?
                .is_none()
            {
                return answer_commit(app, &auth.account, None, &[]);
            }
            asked.push(Asked {
                action: "delete",
                collection,
                rkey,
                record: None,
                status: None,
            });
        }
        _ => {
            let Some(Value::Array(writes)) = body.get("writes") else {
                return Err(invalid("writes must be an array"));
            };
            // As the reference limits a batch.
            if writes.len() > 200 {
                return Err(invalid("Too many writes. Max: 200"));
            }
            // Every write is checked against what the app was let do before
            // a record is looked at. One that cannot be read is refused
            // below, in its turn. A batch is mostly many of a kind, and each
            // kind is looked for once in what may be a long list of scopes.
            let mut allowed: Vec<(Action, String)> = Vec::new();
            for write in writes {
                if let (Ok((_, action)), Ok(collection)) =
                    (action_of(write), collection_field(write))
                {
                    let kind = (action, collection);
                    if !allowed.contains(&kind) {
                        auth.may_write(action, &kind.1)?;
                        allowed.push(kind);
                    }
                }
            }
            for write in writes {
                let (action, _) = action_of(write)?;
                let collection = collection_field(write)?;
                let rkey = match rkey_field(write, action != "create")? {
                    Some(rkey) => rkey,
                    None => next_rkey(),
                };
                let (record, status) = if action == "delete" {
                    (None, None)
                } else {
                    let (record, status) =
                        record_field(app, write, "value", (&collection, &rkey), validate)?;
                    (Some(record), status)
                };
                asked.push(Asked {
                    action,
                    collection,
                    rkey,
                    record,
                    status,
                });
            }
        }
    }
    let writes: Vec<RecordWrite<'_>> = asked
        .iter()
        .map(|a| match (a.action, &a.record) {
            ("create", Some(record)) => RecordWrite::Create {
                collection: &a.collection,
                rkey: &a.rkey,
                record,
            },
            ("update", Some(record)) => RecordWrite::Update {
                collection: &a.collection,
                rkey: &a.rkey,
                record,
            },
            _ => RecordWrite::Delete {
                collection: &a.collection,
                rkey: &a.rkey,
            },
        })
        .collect();
    // A large body takes a small board a second or more to parse and check,
    // and the command line, which does not wait for this server's hold on
    // the store, may have ended the session meanwhile.
    auth.still_there(app)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let done = app
        .store
        .write_expecting(&auth.account.did, &writes, now, &expect)
        .map_err(write_failure)?;
    // A commit through this connection does not show in what the server
    // asks SQLite to learn of others' writes: the subscribers are told here.
    if done.seq.is_some() {
        app.events.poke();
    }
    // A write that changed nothing made no commit, and the answer names
    // none, as the reference's does.
    let commit = done.seq.map(|_| (done.commit, done.rev));
    if single {
        if call.nsid == "com.atproto.repo.deleteRecord" {
            return answer_commit(app, &auth.account, commit, &[]);
        }
        let (Some(first), Some(Some(cid))) = (asked.first(), done.records.first()) else {
            return Err(internal("a write without its record"));
        };
        let mut out = b"{".to_vec();
        field(
            &mut out,
            "uri",
            &format!(
                "at://{}/{}/{}",
                auth.account.did, first.collection, first.rkey
            ),
        );
        out.push(b',');
        field(&mut out, "cid", &cid.to_string());
        if let Some((commit, rev)) = commit {
            out.extend_from_slice(b",\"commit\":{");
            field(&mut out, "cid", &commit.to_string());
            out.push(b',');
            field(&mut out, "rev", &rev.to_string());
            out.push(b'}');
        }
        if let Some(status) = first.status {
            out.push(b',');
            field(&mut out, "validationStatus", status);
        }
        out.push(b'}');
        return Ok(with(200, JSON, out));
    }
    answer_commit(
        app,
        &auth.account,
        commit,
        &asked
            .iter()
            .zip(&done.records)
            .map(|(a, cid)| (a, *cid))
            .collect::<Vec<_>>(),
    )
}

/// The answer to a delete or a batch: the commit made, if one was, and for
/// a batch what each write did.
fn answer_commit(
    _: &App,
    account: &Account,
    commit: Option<(Cid, Tid)>,
    results: &[(&Asked, Option<Cid>)],
) -> Handled {
    let mut out = b"{".to_vec();
    if let Some((cid, rev)) = commit {
        out.extend_from_slice(b"\"commit\":{");
        field(&mut out, "cid", &cid.to_string());
        out.push(b',');
        field(&mut out, "rev", &rev.to_string());
        out.push(b'}');
    }
    if !results.is_empty() {
        if commit.is_some() {
            out.push(b',');
        }
        out.extend_from_slice(b"\"results\":[");
        for (i, (asked, cid)) in results.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            out.push(b'{');
            let kind = match asked.action {
                "create" => "com.atproto.repo.applyWrites#createResult",
                "update" => "com.atproto.repo.applyWrites#updateResult",
                _ => "com.atproto.repo.applyWrites#deleteResult",
            };
            field(&mut out, "$type", kind);
            if let Some(cid) = cid {
                out.push(b',');
                field(
                    &mut out,
                    "uri",
                    &format!("at://{}/{}/{}", account.did, asked.collection, asked.rkey),
                );
                out.push(b',');
                field(&mut out, "cid", &cid.to_string());
                if let Some(status) = asked.status {
                    out.push(b',');
                    field(&mut out, "validationStatus", status);
                }
            }
            out.push(b'}');
        }
        out.push(b']');
    }
    out.push(b'}');
    Ok(with(200, JSON, out))
}

/// The refusal of a write by the store, to the public repo or to one in a space.
pub(crate) fn write_failure(e: WriteError) -> Failure {
    match e {
        WriteError::Store(e) => Failure::from(e),
        WriteError::NoSuchAccount => named("RepoNotFound", e.to_string()),
        WriteError::NoSigningKey | WriteError::KeyNotInDocument | WriteError::Clock => internal(e),
        WriteError::Swap(_) => named("InvalidSwap", e.to_string()),
        WriteError::Deactivated => deactivated(),
        WriteError::BlobNotFound(..) => named("BlobNotFound", e.to_string()),
        WriteError::BlobDiffers(_, _, BlobDifference::Type { .. }) => {
            named("InvalidMimeType", e.to_string())
        }
        WriteError::BlobDiffers(_, _, BlobDifference::Size { .. }) => {
            named("InvalidSize", e.to_string())
        }
        _ => invalid(e.to_string()),
    }
}

/// Begins an upload, once its token has been checked.
pub(crate) fn begin_upload(app: &App, auth: &Auth) -> Result<Intake, Box<Response>> {
    let failed = |what: &str, e: BlobError| Box::new(upload_failed(what, &e));
    // Uploads no record took up are kept an hour and then cleared away,
    // checked for at most once an hour while the server runs.
    if app.cleared.get().elapsed() >= CLEAR_EVERY {
        app.cleared.set(std::time::Instant::now());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        app.store
            .clear_unused_blobs(now)
            .map_err(|e| failed("clearing unused uploads", e.into()))?;
    }
    // However fast an app uploads, no more than this waits to be used. What a move brings
    // is counted at its door instead, once it is here whole.
    let unused = match auth.moving() {
        Some(_) => 0,
        None => app
            .store
            .unused_blob_bytes(&auth.account)
            .map_err(|e| failed("counting unused uploads", e.into()))?,
    };
    if unused >= MAX_UNUSED_BYTES {
        return Err(Box::new(super::refusal(
            429,
            "RateLimitExceeded",
            "1 GiB of uploads here is not yet used by any record: each is cleared an hour after it came",
        )));
    }
    app.store
        .begin_blob(&auth.account)
        .map_err(|e| failed("beginning an upload", e))
}

/// How often uploads no record took up are looked for while the server runs.
const CLEAR_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// The most bytes of uploads no record uses yet that one account may have
/// here: enough for a few long videos at once.
const MAX_UNUSED_BYTES: u64 = 1024 * 1024 * 1024;

/// Ends an upload: the blob is kept for an hour for the record about to
/// refer to it.
pub(crate) fn finish_upload(app: &App, call: &Call, auth: &Auth, intake: Intake) -> Response {
    // The store was let go of while the bytes came in.
    let taken = auth
        .still_there(app)
        .and_then(|()| moving::takes_blob(app, auth, &intake));
    if let Err(refused) = taken {
        return super::failed(&refused);
    }
    let said = blob_type(call.content_type.as_deref());
    // What the app was let upload went by the header, before a byte came. What a
    // move brings stays what the server before this one called it: the account's
    // records call it that too, and could not be saved again if it changed.
    let mime = match auth.moving() {
        None => kept_as(&said, intake.start()),
        Some(_) => &said,
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let info = match app.store.finish_blob(
        &auth.account,
        intake,
        Some(Upload {
            said: &said,
            mime,
            now: i64::try_from(now).unwrap_or(i64::MAX),
        }),
    ) {
        Ok(BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) => info,
        Err(BlobError::TooLarge) => return blob_too_large(),
        Err(e @ BlobError::WrongSize { .. }) => {
            return super::refusal(400, "InvalidRequest", &e.to_string());
        }
        // Writes closed while the upload came in.
        Err(BlobError::Store(solarpds_store::Error::WritesClosed)) => {
            return super::writes_closed(app, &call.nsid)
                .unwrap_or_else(|| super::refusal(503, "ServiceUnavailable", "Writes are closed"));
        }
        Err(e) => return upload_failed("finishing an upload", &e),
    };
    let mut out = b"{\"blob\":".to_vec();
    blob_json(&mut out, &info.cid, &info.mime, info.size);
    out.push(b'}');
    with(200, JSON, out)
}

/// A blob as a record names it, in JSON.
fn blob_json(out: &mut Vec<u8>, cid: &Cid, mime: &str, size: u64) {
    out.extend_from_slice(b"{\"$type\":\"blob\",\"ref\":{\"$link\":");
    json_string(&cid.to_string(), out);
    out.extend_from_slice(b"},\"mimeType\":");
    json_string(mime, out);
    out.extend_from_slice(format!(",\"size\":{size}}}").as_bytes());
}

/// The answer to a file that is larger than one may be, whether that shows before it is
/// sent or only as it comes: the reference's.
pub(crate) fn blob_too_large() -> Response {
    super::refusal(413, "PayloadTooLarge", "the blob is too large")
}

/// The answer when an upload fails for a reason that is here and not in what was sent. The
/// log has the reason, and what was being done, unless the store takes nothing just now or
/// not for this account.
pub(crate) fn upload_failed(what: &str, e: &BlobError) -> Response {
    let (refused, is_full) = match e {
        BlobError::Store(e) => (super::refused(e), e.is_full()),
        _ => (None, false),
    };
    let failure = refused.unwrap_or_else(|| went_wrong(&format_args!("{what}: {e}"), is_full));
    super::failed(&failure)
}

/// A request without a body that a procedure needs, or with one too large.
pub(crate) fn body_refused(why: &str) -> Response {
    super::refusal(400, "InvalidRequest", why)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::Body;
    use crate::respond::auth::authenticate;
    use solarpds_repo::{Curve, SigningKey};
    use solarpds_store::Store;

    #[test]
    fn a_record_key_is_later_than_the_last_but_for_one_from_a_clock_that_was_ahead() {
        const NOW: u64 = 1_800_000_000_000_000;
        const MINUTE: u64 = 60 * 1_000_000;
        let made = |last: Option<u64>| {
            let last = last.map(|at| Tid::from_parts(at, 0x3ff).unwrap());
            rkey_after(last, NOW).unwrap().timestamp_micros()
        };
        assert_eq!(made(None), NOW);
        assert_eq!(made(Some(NOW - 1)), NOW);
        assert_eq!(made(Some(NOW)), NOW + 1);
        // The clock was set back a little, as it is all the time.
        assert_eq!(made(Some(NOW + 4 * MINUTE)), NOW + 4 * MINUTE + 1);
        assert_eq!(made(Some(NOW + 6 * MINUTE)), NOW);
        assert_eq!(made(Some(NOW + 2_000_000 * MINUTE)), NOW);
    }

    #[test]
    fn the_log_says_which_app_password_revoked_another_and_no_name_ends_its_line() {
        let cid = Cid::of_drisl(b"");
        let auth = Auth {
            account: Account {
                id: 1,
                did: "did:web:ada.test".into(),
                commit: cid,
                rev: Tid::from_parts(1, 1).unwrap(),
                data: cid,
                handle: None,
            },
            grant: Grant::AppPassword {
                privileged: false,
                key: "two".into(),
            },
        };
        let all = [("tablet", "one"), ("old\nphone", "two")].map(|(name, key)| AppPassword {
            name: name.into(),
            privileged: true,
            created: 1,
            token_key: key.into(),
        });
        assert_eq!(
            noted("tab\"let", &auth, &all),
            "the app password called \"tab\\\"let\" of did:web:ada.test was revoked by an app that \
             has \"old\\nphone\""
        );
    }

    /// An account that leaves has everybody signed out. An app that was let in before that,
    /// and waits for the store with its settings, is not to hear that they were kept.
    #[test]
    fn settings_that_waited_while_the_account_left_are_refused() {
        const DID: &str = "did:web:left.test";
        let dir = crate::oauth_support::common::TempDir::new("settings-left");
        let path = dir.file("s.db");
        let store = Store::open(&path).unwrap();
        let key = SigningKey::from_bytes(Curve::K256, &[1; 32]).unwrap();
        let now = crate::oauth::unix_micros();
        store.create_account(DID, &key, now).unwrap();
        let account = store.account(DID).unwrap().unwrap();
        let password = store.create_app_password(&account, "app", true, now);
        let hostname = "pds.test".to_owned();
        let app = App::new(store, crate::Config { hostname }).unwrap();
        let sign_in = format!(
            "{{\"identifier\":\"{DID}\",\"password\":\"{}\"}}",
            password.unwrap()
        );
        let session = create_session(&app, &json_body(sign_in.as_bytes()).unwrap()).unwrap();
        let session = match session.body {
            Body::Bytes(session) => json_body(&session).unwrap(),
            _ => Value::Null,
        };
        let token = format!("Bearer {}", text(&session, "accessJwt").unwrap());
        let auth = authenticate(
            &app,
            PUT_PREFERENCES,
            &Credentials::Header(token),
            Needs::Access,
        );
        let auth = auth.unwrap().unwrap();
        let settings = json_body(b"{\"preferences\":[]}").unwrap();
        assert!(put_preferences(&app, &auth, &settings).is_ok());

        let other = rusqlite::Connection::open(&path).unwrap();
        other
            .execute_batch("BEGIN IMMEDIATE; DELETE FROM app_password")
            .unwrap();
        let leaves = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            other.execute_batch("COMMIT").unwrap();
        });
        let refused = put_preferences(&app, &auth, &settings).unwrap_err();
        assert_eq!((refused.status, refused.error), (400, "InvalidToken"));
        leaves.join().unwrap();
    }

    /// What was read of one body is let go of before the next is read, and not
    /// only the store.
    #[test]
    fn there_is_one_body_in_memory_at_a_time() {
        let store = Mutex::new(());
        let take = || store.lock().unwrap();
        let (turn, body, held) = read_then(b"{}", take);
        std::thread::scope(|scope| {
            let next = scope.spawn(|| read_then(b"{}", take).1.is_ok());
            drop(held);
            std::thread::sleep(Duration::from_millis(200));
            assert!(!next.is_finished());
            drop(body);
            drop(turn);
            assert!(next.join().unwrap());
        });
    }

    /// Several writes of one batch are read within the same microsecond, and
    /// the tree takes no path twice.
    #[test]
    fn a_key_that_is_made_is_later_than_every_one_before_it() {
        let keys: Vec<String> = (0..20_000).map(|_| next_rkey()).collect();
        assert!(keys.is_sorted_by(|one, next| one < next));
    }
}
