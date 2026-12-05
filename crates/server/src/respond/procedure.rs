//! What a signed-in account can ask: signing in and out, writes to its
//! repo, blob uploads and its preferences for the app.
//!
//! An account signs in with an app password, and is given two tokens, as
//! the reference implementation gives them: an access token for two hours
//! and a refresh token for ninety days, both JSON Web Tokens signed with a
//! secret only this server knows. Revoking the app password ends at once
//! every session opened with it, the access tokens' as well.

use super::{App, Failure, Handled, JSON, Params, Response, field, internal, invalid, named, with};
use solarpds_drisl::{Cid, Key, Value, from_json, json_string, to_json};
use solarpds_lexicon::Checked;
use solarpds_repo::token;
use solarpds_store::{Account, BlobAdded, BlobError, Expect, Intake, RecordWrite, WriteError};
use solarpds_syntax::{AtIdentifier, Nsid, RecordKey, Tid};

/// How long an access token lasts: two hours.
const ACCESS_SECS: u64 = 2 * 60 * 60;
/// How long a refresh token lasts: ninety days.
const REFRESH_SECS: u64 = 90 * 24 * 60 * 60;
/// How long a used refresh token stays good, for a second request that
/// raced the first: two hours.
const GRACE_SECS: u64 = 2 * 60 * 60;

/// The largest JSON body of a write, in bytes. A record is at most a few
/// hundred kilobytes in practice.
pub(crate) const MAX_WRITE_BODY: usize = 2 * 1024 * 1024;
/// The largest JSON body of anything else.
pub(crate) const MAX_SMALL_BODY: usize = 64 * 1024;

/// What a procedure's body is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    /// JSON, of at most this many bytes.
    Json(usize),
    /// A blob's bytes, streamed into the store.
    Blob,
}

/// Which token a request must carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Needs {
    /// None.
    Nothing,
    /// An access token.
    Access,
    /// An access token, or a service token the account signed for this
    /// method and this server, as the video service brings with an upload.
    AccessOrService,
    /// A refresh token.
    Refresh,
    /// A refresh token, even one past its time: signing out is always
    /// allowed, as the reference allows it.
    RefreshAnyAge,
}

/// The procedures this server answers, with what each takes and needs.
pub(crate) fn procedure(nsid: &str) -> Option<(Takes, Needs)> {
    Some(match nsid {
        "com.atproto.server.createSession" => (Takes::Json(MAX_SMALL_BODY), Needs::Nothing),
        "com.atproto.server.refreshSession" => (Takes::Json(MAX_SMALL_BODY), Needs::Refresh),
        "com.atproto.server.deleteSession" => (Takes::Json(MAX_SMALL_BODY), Needs::RefreshAnyAge),
        "com.atproto.repo.createRecord"
        | "com.atproto.repo.putRecord"
        | "com.atproto.repo.deleteRecord"
        | "com.atproto.repo.applyWrites" => (Takes::Json(MAX_WRITE_BODY), Needs::Access),
        "com.atproto.repo.uploadBlob" => (Takes::Blob, Needs::AccessOrService),
        "app.bsky.actor.putPreferences" => (Takes::Json(MAX_WRITE_BODY), Needs::Access),
        _ => return None,
    })
}

/// The queries that need an access token.
pub(crate) fn signed_in_query(nsid: &str) -> Option<fn(&App, &Auth, &Params<'_>) -> Handled> {
    Some(match nsid {
        "com.atproto.server.getSession" => get_session,
        "app.bsky.actor.getPreferences" => get_preferences,
        "com.atproto.server.getServiceAuth" => get_service_auth,
        _ => return None,
    })
}

/// What a request's head says that a procedure needs, copied out of it so
/// that the body can be read after.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    /// The method's name.
    pub nsid: String,
    /// The `Authorization` header.
    pub authorization: Option<String>,
    /// The `Content-Type` header.
    pub content_type: Option<String>,
}

/// Who a request is from, once its token has been checked.
#[derive(Debug, Clone)]
pub(crate) struct Auth {
    /// The account.
    pub account: Account,
    /// Whether the session was opened with a privileged app password.
    pub privileged: bool,
    /// What a refresh token is called, for a refresh token.
    pub token_id: Option<String>,
    /// The key of the app password the session was opened with, for an
    /// access token or a service token this server made for itself.
    pub app_key: Option<String>,
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn auth_failure(status: u16, error: &'static str, message: &'static str) -> Failure {
    Failure {
        status,
        error,
        message: message.into(),
    }
}

fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    match value.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

fn number(value: &Value, name: &str) -> Option<u64> {
    match value.get(name) {
        Some(Value::Int(n)) => u64::try_from(*n).ok(),
        _ => None,
    }
}

/// Checks the token a request carries, as `needs` says.
pub(crate) fn authenticate(
    app: &App,
    authorization: Option<&str>,
    needs: Needs,
) -> Result<Option<Auth>, Failure> {
    if needs == Needs::Nothing {
        return Ok(None);
    }
    let Some(authorization) = authorization else {
        return Err(auth_failure(401, "AuthMissing", "Authentication Required"));
    };
    let Some(bearer) = authorization
        .split_once(' ')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
    else {
        return Err(auth_failure(
            400,
            "InvalidToken",
            "Unexpected authorization type",
        ));
    };
    let bad = || auth_failure(400, "InvalidToken", "Token could not be verified");
    let (typ, claims) = token::verify(bearer, &app.secret).map_err(|_| bad())?;
    let claims = from_json(&claims).map_err(|_| bad())?;
    let (want_typ, scopes): (&str, &[&str]) = match needs {
        Needs::Access | Needs::AccessOrService => (
            "at+jwt",
            &["com.atproto.appPass", "com.atproto.appPassPrivileged"],
        ),
        _ => ("refresh+jwt", &["com.atproto.refresh"]),
    };
    if typ != want_typ || text(&claims, "aud") != Some(app.did.as_str()) {
        return Err(bad());
    }
    let exp = number(&claims, "exp").ok_or_else(bad)?;
    if exp <= now_secs() && needs != Needs::RefreshAnyAge {
        return Err(auth_failure(400, "ExpiredToken", "Token has expired"));
    }
    if !text(&claims, "scope").is_some_and(|s| scopes.contains(&s)) {
        return Err(auth_failure(400, "InvalidToken", "Bad token scope"));
    }
    let did = text(&claims, "sub").ok_or_else(bad)?;
    let account = app.store.account(did)?.ok_or_else(bad)?;
    let token_id = match needs {
        Needs::Access | Needs::AccessOrService => {
            let name = text(&claims, "app").ok_or_else(bad)?;
            // A token from before app passwords had keys, schema 7, has none.
            // Called expired, which every client answers by refreshing, it is
            // replaced within one request; called invalid, the reference's
            // client would fail with it until it ran out.
            let Some(key) = text(&claims, "appKey") else {
                return Err(auth_failure(400, "ExpiredToken", "Token has expired"));
            };
            // Revoking an app password ends its sessions at once, and one
            // made later with the same name has another key.
            if !app.store.has_app_password(&account, name, key)? {
                return Err(bad());
            }
            (None, Some(key.to_owned()))
        }
        _ => (Some(text(&claims, "jti").ok_or_else(bad)?.to_owned()), None),
    };
    let (token_id, app_key) = token_id;
    let privileged = text(&claims, "scope") == Some("com.atproto.appPassPrivileged");
    Ok(Some(Auth {
        account,
        privileged,
        token_id,
        app_key,
    }))
}

/// Checks the token a request for `nsid` carries, as `needs` says, taking
/// for [`Needs::AccessOrService`] a service token too, told apart as the
/// reference tells them apart: by its naming a method.
pub(crate) fn authenticate_for(
    app: &App,
    authorization: Option<&str>,
    needs: Needs,
    nsid: &str,
) -> Result<Option<Auth>, Failure> {
    if needs == Needs::AccessOrService
        && let Some(bearer) = bearer(authorization)
        && token::claims_unchecked(bearer)
            .and_then(|claims| from_json(&claims).ok())
            .is_some_and(|claims| claims.get("lxm").is_some())
    {
        return service_auth(app, bearer, nsid).map(Some);
    }
    authenticate(app, authorization, needs)
}

/// The token of an `Authorization: Bearer` header.
fn bearer(authorization: Option<&str>) -> Option<&str> {
    authorization?
        .split_once(' ')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
}

/// Checks a service token as the reference does for an upload from another
/// service: signed with the key of an account hosted here, for this server,
/// for this method, and not expired. The account it names is the one the
/// request is from. Errors are the reference's: 401 with a reason.
fn service_auth(app: &App, bearer: &str, nsid: &str) -> Result<Auth, Failure> {
    let refused = |error: &'static str, message: &'static str| auth_failure(401, error, message);
    let claims = token::claims_unchecked(bearer)
        .and_then(|claims| from_json(&claims).ok())
        .ok_or_else(|| refused("BadJwt", "poorly formatted jwt"))?;
    let iss = text(&claims, "iss").ok_or_else(|| refused("BadJwtIss", "jwt has no issuer"))?;
    let account = app
        .store
        .account(iss)?
        .ok_or_else(|| refused("BadJwtIss", "the issuer has no account here"))?;
    let key = app
        .store
        .service_token_key(&account)?
        .ok_or_else(|| refused("BadJwtIss", "missing or bad key in did doc"))?;
    let claims = token::verify_service(bearer, &key).map_err(|e| match e {
        token::TokenError::Malformed => refused("BadJwt", "poorly formatted jwt"),
        token::TokenError::BadSignature => {
            refused("BadJwtSignature", "jwt signature does not match jwt issuer")
        }
    })?;
    let claims = from_json(&claims).map_err(|_| refused("BadJwt", "poorly formatted jwt"))?;
    // The claims checked are those signed, which are the ones read above.
    if text(&claims, "iss") != Some(iss) {
        return Err(refused("BadJwt", "poorly formatted jwt"));
    }
    let exp = number(&claims, "exp").ok_or_else(|| refused("BadJwt", "jwt has no expiry"))?;
    if exp <= now_secs() {
        return Err(refused("JwtExpired", "jwt expired"));
    }
    if text(&claims, "aud") != Some(app.did.as_str()) {
        return Err(refused(
            "BadJwtAudience",
            "jwt audience does not match service did",
        ));
    }
    if text(&claims, "lxm") != Some(nsid) {
        return Err(refused(
            "BadJwtLexiconMethod",
            "bad jwt lexicon method (\"lxm\")",
        ));
    }
    // Made by `getServiceAuth` for a session, it names that session's app
    // password, and is good only while the app password is: revoking one
    // ends at once what it opened, an upload's token included.
    let app_key = text(&claims, "appKey").ok_or_else(|| {
        refused(
            "BadJwt",
            "the token was not made here for a signed-in session",
        )
    })?;
    if !app.store.has_app_password_key(&account, app_key)? {
        return Err(refused(
            "BadJwt",
            "the app password the token was made for has been revoked",
        ));
    }
    Ok(Auth {
        account,
        privileged: false,
        token_id: None,
        app_key: Some(app_key.to_owned()),
    })
}

/// A token pair for a session, and the refresh token kept.
fn tokens(
    app: &App,
    account: &Account,
    (app_password, token_key): (&str, &str),
    privileged: bool,
    refresh_id: &str,
) -> Result<(String, String, u64), Failure> {
    let now = now_secs();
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
    let mut bytes = [0u8; 32];
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(internal)?;
    Ok(token::base64url(&bytes))
}

/// The answer to signing in or refreshing: the tokens and who it is.
fn session_answer(app: &App, account: &Account, access: Option<(&str, &str)>) -> Handled {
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
    if let Some(doc) = app.store.did_doc(account)? {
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
fn nothing() -> Response {
    Response {
        status: 200,
        headers: vec![("access-control-allow-origin", "*".into())],
        body: super::Body::Bytes(Vec::new()),
    }
}

fn micros(secs: u64) -> u64 {
    secs.saturating_mul(1_000_000)
}

fn json_body(body: &[u8]) -> Result<Value, Failure> {
    let value = from_json(body).map_err(|e| invalid(format!("the body is not valid JSON: {e}")))?;
    if !matches!(value, Value::Map(_)) {
        return Err(invalid("the body must be a JSON object"));
    }
    Ok(value)
}

/// Answers a procedure whose body is JSON.
pub(crate) fn answer_json(app: &App, call: &Call, auth: Option<&Auth>, body: &[u8]) -> Response {
    let answered = match (call.nsid.as_str(), auth) {
        ("com.atproto.server.createSession", _) => create_session(app, body),
        ("com.atproto.server.refreshSession", Some(auth)) => refresh_session(app, auth),
        ("com.atproto.server.deleteSession", Some(auth)) => delete_session(app, auth),
        ("app.bsky.actor.putPreferences", Some(auth)) => put_preferences(app, auth, body),
        (_, Some(auth)) => write(app, call, auth, body),
        _ => Err(auth_failure(401, "AuthMissing", "Authentication Required")),
    };
    answered.unwrap_or_else(|failure| {
        // A write the store refused because writes closed while it came
        // in: told when to come back, as one turned away at its head is.
        if failure.status == 503
            && let Some(refused) = super::writes_closed(app, &call.nsid)
        {
            return refused;
        }
        super::refusal(failure.status, failure.error, &failure.message)
    })
}

fn create_session(app: &App, body: &[u8]) -> Handled {
    let body = json_body(body)?;
    let identifier = text(&body, "identifier").ok_or_else(|| invalid("identifier is required"))?;
    let password = text(&body, "password").ok_or_else(|| invalid("password is required"))?;
    let refused = || {
        auth_failure(
            401,
            "AuthenticationRequired",
            "Invalid identifier or password",
        )
    };
    let account = match AtIdentifier::new(identifier) {
        Ok(AtIdentifier::Did(did)) => app.store.account(did.as_str())?,
        Ok(AtIdentifier::Handle(handle)) => app.store.account_by_handle(handle.as_str())?,
        Err(_) => None,
    }
    .ok_or_else(refused)?;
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
    let now = now_secs();
    app.store
        .keep_refresh_token(&id, &account, &found.name, micros(expires), micros(now))?;
    session_answer(app, &account, Some((&access, &refresh)))
}

fn refresh_session(app: &App, auth: &Auth) -> Handled {
    let id = auth
        .token_id
        .as_deref()
        .ok_or_else(|| internal("a refresh without its token"))?;
    let candidate = new_token_id()?;
    let now = now_secs();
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

fn delete_session(app: &App, auth: &Auth) -> Handled {
    if let Some(id) = &auth.token_id {
        app.store.revoke_refresh_token(id)?;
    }
    Ok(nothing())
}

fn get_session(app: &App, auth: &Auth, _: &Params<'_>) -> Handled {
    session_answer(app, &auth.account, None)
}

/// The kind of preference that holds the birth date. The reference shows it
/// only to a full session, never to one opened with an app password, and
/// every session here is one of those.
const PERSONAL_DETAILS: &str = "app.bsky.actor.defs#personalDetailsPref";
/// A kind the reference works out from the birth date when it is read, and
/// never keeps.
const DECLARED_AGE: &str = "app.bsky.actor.defs#declaredAgePref";

/// Whether a preference's kind is the app's, as the reference has it:
/// `app.bsky` or under it.
fn app_preference(kind: &str) -> bool {
    kind == "app.bsky" || kind.starts_with("app.bsky.")
}

/// The preferences kept, as a list.
fn stored_preferences(app: &App, auth: &Auth) -> Result<Vec<Value>, Failure> {
    let Some(bytes) = app.store.preferences(&auth.account)? else {
        return Ok(Vec::new());
    };
    match Value::decode(&bytes).map_err(internal)? {
        Value::Array(items) => Ok(items),
        _ => Err(internal("the preferences kept are not a list")),
    }
}

fn get_preferences(app: &App, auth: &Auth, _: &Params<'_>) -> Handled {
    // What an app password may see: the app's own, short of the birth date.
    let shown: Vec<Value> = stored_preferences(app, auth)?
        .into_iter()
        .filter(|p| text(p, "$type").is_some_and(|t| app_preference(t) && t != PERSONAL_DETAILS))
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

/// Whether no service token may be made for a method. Compared without
/// regard to case, as the reference compares: a service may well read
/// `COM.ATPROTO...` as `com.atproto...`.
pub(crate) fn protected_method(lxm: &str) -> bool {
    PROTECTED_METHODS
        .iter()
        .any(|m| m.eq_ignore_ascii_case(lxm))
}

/// Whether a method needs a privileged app password, as direct messages do.
/// Compared without regard to case, as above.
pub(crate) fn privileged_method(lxm: &str) -> bool {
    let lxm = lxm.to_ascii_lowercase();
    lxm.starts_with("chat.bsky.") || lxm == "com.atproto.server.createaccount"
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
        if privileged_method(lxm) && !auth.privileged {
            return Err(invalid(format!(
                "insufficient access to request a service auth token for the following method: {lxm}"
            )));
        }
    }
    let now = now_secs();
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
    // service, names the app password whose session asked for it, so that
    // revoking that app password ends it too. Other services are not told.
    if aud.as_ref() == app.did.as_str()
        && let Some(key) = &auth.app_key
    {
        claims.push(b',');
        field(&mut claims, "appKey", key);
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

fn put_preferences(app: &App, auth: &Auth, body: &[u8]) -> Handled {
    let body = json_body(body)?;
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
    if kinds.contains(&PERSONAL_DETAILS) {
        return Err(invalid(format!(
            "Do not have authorization to set preferences: {PERSONAL_DETAILS}"
        )));
    }
    // The new list replaces what an app password may set. What it may not,
    // the birth date and anything kept from before that is not the app's,
    // stays as it was. The declared age is worked out, never kept.
    let mut kept: Vec<Value> = stored_preferences(app, auth)?
        .into_iter()
        .filter(|p| text(p, "$type").is_none_or(|t| !app_preference(t) || t == PERSONAL_DETAILS))
        .collect();
    kept.extend(
        items
            .iter()
            .filter(|p| text(p, "$type") != Some(DECLARED_AGE))
            .cloned(),
    );
    let mut bytes = Vec::new();
    if !Value::Array(kept).encode(&mut bytes) {
        return Err(invalid("a preference holds a link that is not a CID"));
    }
    app.store.set_preferences(&auth.account, &bytes)?;
    Ok(nothing())
}

/// The account a write names as its repo, which must be the one signed in.
fn writing_to(auth: &Auth, body: &Value) -> Result<(), Failure> {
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

fn cid_field(body: &Value, name: &str) -> Result<Option<Cid>, Failure> {
    match body.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Text(text)) => Cid::parse(text)
            .map(Some)
            .map_err(|_| invalid(format!("{name} must be a CID"))),
        Some(_) => Err(invalid(format!("{name} must be a CID"))),
    }
}

fn collection_field(value: &Value) -> Result<String, Failure> {
    let collection = text(value, "collection").ok_or_else(|| invalid("collection is required"))?;
    Nsid::new(collection).map_err(|_| invalid("collection must be a valid NSID"))?;
    Ok(collection.to_owned())
}

fn rkey_field(value: &Value, required: bool) -> Result<Option<String>, Failure> {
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
fn validate_field(body: &Value) -> Result<Option<bool>, Failure> {
    match body.get("validate") {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(invalid("validate must be a boolean")),
    }
}

/// A record as given in JSON, prepared as the reference prepares one: its
/// collection taken as its `$type` if it has none, and refused if it names
/// another; checked as the data model requires; checked against its lexicon
/// unless `validate` is false; and encoded. With the encoding comes what
/// the lexicon check found, `valid` or `unknown`, or nothing if there was
/// none. A type no lexicon here describes is `unknown`, and refused if
/// `validate` is true.
fn record_field(
    app: &App,
    value: &Value,
    name: &str,
    (collection, rkey): (&str, &str),
    validate: Option<bool>,
) -> Result<(Vec<u8>, Option<&'static str>), Failure> {
    let record = match value.get(name) {
        None => return Err(invalid(format!("{name} is required"))),
        Some(record @ Value::Map(map)) => match map.get("$type") {
            None => {
                let mut map = map.clone();
                map.insert(Key("$type".to_owned()), Value::Text(collection.to_owned()));
                std::borrow::Cow::Owned(Value::Map(map))
            }
            Some(Value::Text(t)) if t == collection => std::borrow::Cow::Borrowed(record),
            Some(other) => {
                let got = match other {
                    Value::Text(t) => t.as_str(),
                    _ => "something other than a string",
                };
                return Err(invalid(format!(
                    "Invalid $type: expected {collection}, got {got}"
                )));
            }
        },
        Some(_) => return Err(invalid(format!("{name} must be an object"))),
    };
    solarpds_repo::check_data(&record).map_err(|e| invalid(format!("{name}: {e}")))?;
    let status = match validate {
        Some(false) => None,
        _ => match app
            .catalog
            .get_or_init(solarpds_lexicon::builtin)
            .validate_record(collection, rkey, &record)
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
        let mut bytes = [0u8; 2];
        use std::io::Read;
        let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
        u16::from_le_bytes(bytes) & 0x3ff
    })
}

fn next_rkey() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let mut last = LAST_RKEY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let next = Tid::next(*last, now, clock_id());
    if next.is_some() {
        *last = next;
    }
    next.map(|t| t.to_string()).unwrap_or_default()
}

/// A write to a deactivated account, refused as the reference refuses it:
/// when it looks the account up, before the records are looked at, as an
/// authentication failure.
fn deactivated() -> Failure {
    Failure {
        status: 401,
        error: "AccountDeactivated",
        message: "Account is deactivated".into(),
    }
}

fn write(app: &App, call: &Call, auth: &Auth, body: &[u8]) -> Handled {
    let body = json_body(body)?;
    writing_to(auth, &body)?;
    if app.store.account_status(&auth.account)?.is_some() {
        return Err(deactivated());
    }
    let mut expect = Expect {
        commit: cid_field(&body, "swapCommit")?,
        records: Vec::new(),
    };
    let validate = validate_field(&body)?;
    let mut asked = Vec::new();
    let single = call.nsid != "com.atproto.repo.applyWrites";
    match call.nsid.as_str() {
        "com.atproto.repo.createRecord" => {
            let collection = collection_field(&body)?;
            let rkey = rkey_field(&body, false)?.unwrap_or_else(next_rkey);
            let (record, status) =
                record_field(app, &body, "record", (&collection, &rkey), validate)?;
            asked.push(Asked {
                action: "create",
                collection,
                rkey,
                record: Some(record),
                status,
            });
        }
        "com.atproto.repo.putRecord" => {
            let collection = collection_field(&body)?;
            let rkey = rkey_field(&body, true)?.unwrap_or_default();
            // Whether it creates or replaces depends on what is there now.
            let exists = app
                .store
                .record(&auth.account, &collection, &rkey)?
                .is_some();
            if body.get("swapRecord").is_some() {
                expect.records.push((0, cid_field(&body, "swapRecord")?));
            }
            let (record, status) =
                record_field(app, &body, "record", (&collection, &rkey), validate)?;
            asked.push(Asked {
                action: if exists { "update" } else { "create" },
                collection,
                rkey,
                record: Some(record),
                status,
            });
        }
        "com.atproto.repo.deleteRecord" => {
            let collection = collection_field(&body)?;
            let rkey = rkey_field(&body, true)?.unwrap_or_default();
            if let Some(cid) = cid_field(&body, "swapRecord")? {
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
            for write in writes {
                let action = match text(write, "$type") {
                    Some("com.atproto.repo.applyWrites#create") => "create",
                    Some("com.atproto.repo.applyWrites#update") => "update",
                    Some("com.atproto.repo.applyWrites#delete") => "delete",
                    _ => {
                        return Err(invalid(
                            "each write must be a create, an update or a delete",
                        ));
                    }
                };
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

fn write_failure(e: WriteError) -> Failure {
    match e {
        WriteError::Store(e) => Failure::from(e),
        WriteError::NoSuchAccount => named("RepoNotFound", e.to_string()),
        WriteError::NoSigningKey | WriteError::KeyNotInDocument | WriteError::Clock => internal(e),
        WriteError::Swap(_) => named("InvalidSwap", e.to_string()),
        WriteError::Deactivated => deactivated(),
        WriteError::BlobNotFound(..) | WriteError::BlobDiffers(..) => {
            named("BlobNotFound", e.to_string())
        }
        _ => invalid(e.to_string()),
    }
}

/// Begins an upload, once its token has been checked.
pub(crate) fn begin_upload(app: &App, auth: &Auth) -> Result<Intake, Box<Response>> {
    let failed = |what: &str, e: &dyn std::fmt::Display| {
        super::log(format_args!("{what}: {e}"));
        Box::new(super::refusal(
            500,
            "InternalServerError",
            "Internal Server Error",
        ))
    };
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
            .map_err(|e| failed("clearing unused uploads", &e))?;
    }
    // However fast an app uploads, no more than this waits to be used.
    let unused = app
        .store
        .unused_blob_bytes(&auth.account)
        .map_err(|e| failed("counting unused uploads", &e))?;
    if unused >= MAX_UNUSED_BYTES {
        return Err(Box::new(super::refusal(
            429,
            "RateLimitExceeded",
            "1 GiB of uploads here is not yet used by any record: each is cleared an hour after it came",
        )));
    }
    app.store
        .begin_blob(&auth.account)
        .map_err(|e| failed("beginning an upload", &e))
}

/// How often uploads no record took up are looked for while the server runs.
const CLEAR_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// The most bytes of uploads no record uses yet that one account may have
/// here: enough for a few long videos at once.
const MAX_UNUSED_BYTES: u64 = 1024 * 1024 * 1024;

/// Ends an upload: the blob is kept for an hour for the record about to
/// refer to it.
pub(crate) fn finish_upload(app: &App, call: &Call, auth: &Auth, intake: Intake) -> Response {
    let mime = call
        .content_type
        .as_deref()
        .map(|m| {
            m.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|m| !m.is_empty() && m.contains('/') && m.bytes().all(|b| b.is_ascii_graphic()))
        .unwrap_or_else(|| "application/octet-stream".into());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let info = match app.store.finish_blob(
        &auth.account,
        intake,
        Some((&mime, i64::try_from(now).unwrap_or(i64::MAX))),
    ) {
        Ok(BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) => info,
        Err(BlobError::TooLarge) => {
            return super::refusal(400, "BlobTooLarge", "the blob is too large");
        }
        Err(e @ BlobError::WrongSize { .. }) => {
            return super::refusal(400, "InvalidRequest", &e.to_string());
        }
        // Writes closed while the upload came in.
        Err(BlobError::Store(solarpds_store::Error::WritesClosed)) => {
            return super::writes_closed(app, &call.nsid)
                .unwrap_or_else(|| super::refusal(503, "ServiceUnavailable", "Writes are closed"));
        }
        Err(e) => {
            super::log(format_args!("finishing an upload: {e}"));
            return super::refusal(500, "InternalServerError", "Internal Server Error");
        }
    };
    let mut out = b"{\"blob\":{\"$type\":\"blob\",\"ref\":{\"$link\":".to_vec();
    json_string(&info.cid.to_string(), &mut out);
    out.extend_from_slice(b"},\"mimeType\":");
    json_string(&info.mime, &mut out);
    out.extend_from_slice(format!(",\"size\":{}}}}}", info.size).as_bytes());
    with(200, JSON, out)
}

/// A request without a body that a procedure needs, or with one too large.
pub(crate) fn body_refused(why: &str) -> Response {
    super::refusal(400, "InvalidRequest", why)
}
