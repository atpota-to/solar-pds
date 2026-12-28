//! Who a request is from, and what they may do.
//!
//! Four kinds of token come with requests. An app password's session has
//! an access token and a refresh token, signed with a secret only this
//! server knows. A service token is signed with an account's own key, for
//! another service to use here in its name. And an app someone signed in to
//! with OAuth has an access token made in [`crate::oauth`], with a proof in
//! each request that the app holds the key the token is bound to. A tool that
//! moves an account has tokens of [`crate::moving`], signed with a secret of
//! their own.
//!
//! An app password may do what its owner may, short of a few things. An
//! OAuth session may do only what the person agreed to when they signed in.
//! Every method that takes a token therefore has a line in
//! [`Auth::may_ask`] saying how that is checked, and one without a line is
//! closed to both. What a session of a move may ask is in a table of its own,
//! [`crate::moving::TABLE`], which [`authenticate`] looks at.

use super::procedure::{
    GET_PREFERENCES, LIST_APP_PASSWORDS, PUT_PREFERENCES, REVOKE_APP_PASSWORD, number,
    privileged_method, text,
};
use super::proxy::APPVIEW;
use super::{App, Call, Failure, own};
use crate::moving::{self, Line, Turn, Way};
use crate::oauth::{self, unix_secs};
use solarpds_drisl::{Value, from_json};
use solarpds_oauth::scope::{
    Action, Permissions, is_space_method, needed_blob, needed_repo, needed_rpc,
};
use solarpds_oauth::session::access_is_over;
use solarpds_oauth::tokens::SessionId;
use solarpds_repo::{PublicKey, token};
use solarpds_store::{Account, DoorId};
use std::sync::MutexGuard;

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

/// What a request's head says of who sent it, with all of it checked that
/// can be without the store.
#[derive(Debug, Clone)]
pub(crate) enum Credentials {
    /// Nothing.
    None,
    /// An `Authorization` header of any kind but DPoP, as it was sent.
    Header(String),
    /// An OAuth access token made here and not past its time, with a proof
    /// for this request signed with the key the token is bound to. Whether
    /// its session is still there, and the proof new, is for the store and
    /// the memory of proofs to say.
    Proved(Proved),
    /// A DPoP header or token that is no good, with what to say about it if
    /// the method needs one.
    Refused(Failure),
}

/// An OAuth access token and its proof, both good.
#[derive(Debug, Clone)]
pub(crate) struct Proved {
    /// The session the token is for.
    pub session: SessionId,
    /// How many times the session had been refreshed when it was made, and
    /// one more.
    pub generation: u32,
    /// The account's DID.
    pub did: String,
    /// The thumbprint of the key the token is bound to.
    pub jkt: String,
    /// When the token runs out, in seconds.
    pub expires: u64,
    /// What the client named the proof.
    pub jti: String,
    /// The minute the proof's nonce belongs to.
    pub counter: u64,
}

/// Who a request is from, once its token has been checked.
#[derive(Debug, Clone)]
pub(crate) struct Auth {
    /// The account.
    pub account: Account,
    /// What the token lets its bearer do.
    pub grant: Grant,
}

/// What a token lets its bearer do.
#[derive(Debug, Clone)]
pub(crate) enum Grant {
    /// What an app password may.
    AppPassword {
        /// Whether it is a privileged one, which may read private messages.
        privileged: bool,
        /// The key of the app password the session was opened with.
        key: String,
    },
    /// What the person agreed to for one app.
    Oauth {
        /// The session.
        session: SessionId,
        /// What they agreed to.
        scopes: Permissions,
    },
    /// To refresh an app password's session, or end it.
    Refresh {
        /// What the refresh token is called.
        id: String,
    },
    /// To move the account, through a door that the owner opened.
    Moving {
        /// Which way it leads.
        way: Way,
        /// The door.
        door: DoorId,
        /// What is asked, of all that may be.
        line: &'static Line,
        /// One of the few requests that a door has at once.
        turn: Turn,
    },
}

/// A refusal of the token itself.
pub(crate) fn auth_failure(status: u16, error: &'static str, message: &'static str) -> Failure {
    Failure::new(status, error, message)
}

/// The refusal of something the person did not agree to, as the reference
/// words it. An app that reads it knows what to ask for.
pub(crate) fn missing(scope: &str) -> Failure {
    Failure::new(
        403,
        "ScopeMissingError",
        format!("Missing required scope \"{scope}\""),
    )
}

/// The refusal of a method no OAuth session may ask.
fn not_for_oauth() -> Failure {
    auth_failure(
        403,
        "Forbidden",
        "OAuth credentials are not supported for this endpoint",
    )
}

/// The refusal of an OAuth token whose session has ended.
fn session_over() -> Failure {
    auth_failure(401, "invalid_token", "Invalid token")
}

/// The refusal of a token that is good, for something else.
fn bad_scope() -> Failure {
    auth_failure(400, "InvalidToken", "Bad token scope")
}

/// What an app password may ask of all that takes an access token: every one that is
/// answered here for an account's own session, by name, so that one that is added is
/// closed to it until somebody has thought about it.
const BY_APP_PASSWORD: [&str; 11] = [
    "com.atproto.server.getSession",
    "com.atproto.server.getServiceAuth",
    "com.atproto.repo.createRecord",
    "com.atproto.repo.putRecord",
    "com.atproto.repo.applyWrites",
    "com.atproto.repo.deleteRecord",
    "com.atproto.repo.uploadBlob",
    GET_PREFERENCES,
    PUT_PREFERENCES,
    LIST_APP_PASSWORDS,
    REVOKE_APP_PASSWORD,
];

/// The same for a refresh token.
const BY_REFRESH_TOKEN: [&str; 2] = [
    "com.atproto.server.refreshSession",
    "com.atproto.server.deleteSession",
];

impl Auth {
    /// Whether the token is an OAuth session's.
    pub(crate) fn is_oauth(&self) -> bool {
        matches!(self.grant, Grant::Oauth { .. })
    }

    /// The door that a session of a move came through, and which way that leads.
    pub(crate) fn moving(&self) -> Option<(Way, &DoorId)> {
        match &self.grant {
            Grant::Moving { way, door, .. } => Some((*way, door)),
            Grant::AppPassword { .. } | Grant::Oauth { .. } | Grant::Refresh { .. } => None,
        }
    }

    /// The turn that a request through a door has, for whoever needs it for longer than
    /// this is there.
    pub(crate) fn turn(&self) -> Option<Turn> {
        match &self.grant {
            Grant::Moving { turn, .. } => Some(turn.clone()),
            Grant::AppPassword { .. } | Grant::Oauth { .. } | Grant::Refresh { .. } => None,
        }
    }

    /// Whether the connection that this brings a body on may be given to a newcomer when
    /// there is none left: that of an app that somebody signed in to, or of a tool that
    /// moves an account, but not the owner's own.
    pub(crate) fn gives_way(&self) -> bool {
        self.is_oauth() || self.moving().is_some()
    }

    /// Checks that `nsid`, a method this server answers itself, is one the
    /// bearer may ask, as far as can be told from the request's head, of
    /// which `content_type` is that header. What the body says, or the
    /// query, is checked where it is read: [`Auth::may_write`] and
    /// [`Auth::may_call`].
    pub(super) fn may_ask(&self, nsid: &str, content_type: Option<&str>) -> Result<(), Failure> {
        // What is about to be refused has another way of being done, or none.
        let not_here = || own::not_here(nsid, &Credentials::None);
        let scopes = match &self.grant {
            Grant::Oauth { scopes, .. } => scopes,
            Grant::AppPassword { .. } if BY_APP_PASSWORD.contains(&nsid) => return Ok(()),
            Grant::Refresh { .. } if BY_REFRESH_TOKEN.contains(&nsid) => return Ok(()),
            Grant::AppPassword { .. } | Grant::Refresh { .. } => return Err(not_here()),
            // Its table was looked at with its token.
            Grant::Moving { .. } => return Ok(()),
        };
        let some_repo = |action| {
            if scopes.any_repo() {
                Ok(())
            } else {
                Err(missing(&needed_repo(action, "*")))
            }
        };
        match nsid {
            // Anyone signed in may know who they are.
            "com.atproto.server.getSession" => Ok(()),
            // The service and the method are in the query.
            "com.atproto.server.getServiceAuth" => Ok(()),
            // The collections are in the body. An app that may write to none
            // is turned away before it has sent one.
            "com.atproto.repo.createRecord"
            | "com.atproto.repo.putRecord"
            | "com.atproto.repo.applyWrites" => some_repo(Action::Create),
            "com.atproto.repo.deleteRecord" => some_repo(Action::Delete),
            "com.atproto.repo.uploadBlob" => {
                let mime = blob_type(content_type);
                if scopes.blob(&mime) {
                    Ok(())
                } else {
                    Err(missing(&needed_blob(&mime)))
                }
            }
            // The reference asks for these as calls to the AppView, whose
            // they were before servers kept them. An app that names another
            // service is sent there instead: `proxy::preferences_elsewhere`.
            GET_PREFERENCES | PUT_PREFERENCES => self.may_call(APPVIEW, nsid),
            // The status and the name are the reference's. The words are for whoever pressed
            // the button, and say where it is done.
            LIST_APP_PASSWORDS | REVOKE_APP_PASSWORD => {
                Err(auth_failure(403, "Forbidden", own::APP_PASSWORDS))
            }
            _ => Err(not_for_oauth()),
        }
    }

    /// Checks that the bearer may do `action` to a record in `collection`.
    pub(super) fn may_write(&self, action: Action, collection: &str) -> Result<(), Failure> {
        match &self.grant {
            Grant::Oauth { scopes, .. } if !scopes.repo(action, collection) => {
                Err(missing(&needed_repo(action, collection)))
            }
            Grant::Oauth { .. } | Grant::AppPassword { .. } => Ok(()),
            Grant::Refresh { .. } => Err(bad_scope()),
            Grant::Moving { .. } => Err(moving::not_for_a_move()),
        }
    }

    /// Checks that the bearer may call the method `lxm` of `service`, a
    /// `did#service`, as the account. For an app password that is for
    /// [`privileged_method`] to say, and its refusals differ from place to
    /// place, so only an OAuth session is refused here.
    pub(super) fn may_call(&self, service: &str, lxm: &str) -> Result<(), Failure> {
        match &self.grant {
            Grant::Oauth { scopes, .. } if !scopes.rpc(service, lxm) => {
                Err(missing(&needed_rpc(service, lxm)))
            }
            Grant::Oauth { .. } | Grant::AppPassword { .. } => Ok(()),
            Grant::Refresh { .. } => Err(bad_scope()),
            Grant::Moving { .. } => Err(moving::not_for_a_move()),
        }
    }

    /// Whether `lxm` is a method that only a privileged app password may
    /// call, and this is another; or one for spaces, which none may, here or
    /// on another server. What an OAuth session may call is in its scopes,
    /// private messages with the rest.
    pub(super) fn lacks_privilege(&self, lxm: &str) -> bool {
        match self.grant {
            Grant::AppPassword { privileged, .. } => {
                is_space_method(lxm) || (privileged_method(lxm) && !privileged)
            }
            Grant::Oauth { .. } => false,
            Grant::Refresh { .. } | Grant::Moving { .. } => true,
        }
    }

    /// The same for a token that names no method, and would do for every one of
    /// the service `did`: whether that is the one with Bluesky's private
    /// messages, and this an app password that may not read them.
    pub(super) fn lacks_privilege_at(&self, did: &str) -> bool {
        let ordinary = matches!(
            self.grant,
            Grant::AppPassword {
                privileged: false,
                ..
            }
        );
        ordinary && did.eq_ignore_ascii_case("did:web:api.bsky.chat")
    }

    /// Checks once more that what the token was made with is there, an OAuth
    /// session, an app password or a door, for a caller that let go of the store
    /// since it was last looked for, to read a body or ask another server.
    /// Someone may have ended it meanwhile, and what they ended must not
    /// write after that. The command line can end one even while the store
    /// is held here, so this is asked again just before a write.
    pub(crate) fn still_there(&self, app: &App) -> Result<(), Failure> {
        match &self.grant {
            Grant::Moving {
                way, door, line, ..
            } => moving::stands(app, &self.account, (*way, door), line).map(drop),
            Grant::Oauth { session, .. }
                if app.store.oauth_session(session.as_bytes())?.is_none() =>
            {
                Err(session_over())
            }
            Grant::AppPassword { key, .. }
                if !app.store.has_app_password_key(&self.account, key)? =>
            {
                Err(auth_failure(
                    400,
                    "InvalidToken",
                    "Token could not be verified",
                ))
            }
            Grant::Oauth { .. } | Grant::AppPassword { .. } | Grant::Refresh { .. } => Ok(()),
        }
    }
}

/// What an upload is called in its `Content-Type` header: in lower case, without
/// parameters. Scopes go by it, and the store where nothing else says what it is.
pub(crate) fn blob_type(content_type: Option<&str>) -> String {
    content_type
        .map(|m| {
            m.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|m| !m.is_empty() && m.contains('/') && m.bytes().all(|b| b.is_ascii_graphic()))
        .unwrap_or_else(|| "application/octet-stream".into())
}

/// Checks the token a request for `nsid` carries, as `needs` says. That of a session of a
/// move is refused here if it is not to ask that. What any other may ask is for
/// [`Auth::may_ask`].
pub(crate) fn authenticate(
    app: &App,
    nsid: &str,
    credentials: &Credentials,
    needs: Needs,
) -> Result<Option<Auth>, Failure> {
    if needs == Needs::Nothing {
        return Ok(None);
    }
    let refresh = matches!(needs, Needs::Refresh | Needs::RefreshAnyAge);
    match credentials {
        Credentials::None => Err(auth_failure(401, "AuthMissing", "Authentication Required")),
        Credentials::Header(header) => match moving::session(app, credentials, nsid, needs)? {
            Some(auth) => Ok(Some(auth)),
            None => session_auth(app, header, needs).map(Some),
        },
        // An OAuth session is refreshed and ended at endpoints of its own.
        Credentials::Proved(_) | Credentials::Refused(_) if refresh => Err(not_for_oauth()),
        Credentials::Proved(proved) => oauth_auth(app, proved).map(Some),
        Credentials::Refused(why) => Err(why.clone()),
    }
}

/// The service token `call` carries, if its method takes one and it is one.
/// It is told from a session's token as the reference tells them apart: by
/// its naming a method.
fn service_token(call: &Call, needs: Needs) -> Option<&str> {
    let Credentials::Header(header) = &call.credentials else {
        return None;
    };
    let bearer = bearer(header).filter(|_| needs == Needs::AccessOrService)?;
    let claims = from_json(&token::claims_unchecked(bearer)?).ok()?;
    claims.get("lxm").map(|_| bearer)
}

/// Checks the token `call` carries, as `needs` says, and that its bearer
/// may ask this. `app` takes the store, which is let go of while a service
/// token's signature is checked: that is slow, and anyone may send one.
pub(super) fn authenticate_for<'a>(
    app: &dyn Fn() -> MutexGuard<'a, App>,
    call: &Call,
    needs: Needs,
) -> Result<Option<Auth>, Failure> {
    let service = match service_token(call, needs) {
        Some(bearer) => {
            let key = issuer_key(&app(), bearer)?;
            Some(signed_claims(bearer, &key)?)
        }
        None => None,
    };
    let app = &*app();
    let auth = match &service {
        Some(claims) => Some(service_auth(app, claims, &call.nsid)?),
        None => authenticate(app, &call.nsid, &call.credentials, needs)?,
    };
    if let Some(auth) = &auth {
        auth.may_ask(&call.nsid, call.content_type.as_deref())?;
    }
    Ok(auth)
}

/// The token of an `Authorization: Bearer` header.
pub(crate) fn bearer(authorization: &str) -> Option<&str> {
    authorization
        .split_once(' ')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
}

/// Finds the session an OAuth token is for, and checks that the proof that
/// came with it has not been used before.
fn oauth_auth(app: &App, proved: &Proved) -> Result<Auth, Failure> {
    let row = app
        .store
        .oauth_session(proved.session.as_bytes())?
        .ok_or_else(session_over)?;
    // A token is made only once its session has a key, and a session keeps
    // the key it was given. The account is compared for the same reason a
    // lock is tried after it is turned.
    if row.dpop_jkt.as_deref() != Some(proved.jkt.as_str()) || row.account.did != proved.did {
        return Err(session_over());
    }
    // The wall clock was asked already, with the store free. It may stand
    // at an hour long gone, where the newest thing in the store says that
    // it is later, or the session's own row does.
    let hour = app.oauth.hour(&app.store)?;
    let recall = app.oauth.recall(&proved.session);
    let rules = oauth::row(&row);
    if access_is_over(&rules, proved.generation, proved.expires, &recall, hour) {
        return Err(auth_failure(401, "invalid_token", "Token expired"));
    }
    app.oauth.use_proof(proved)?;
    app.oauth.seen(&proved.session, proved.generation);
    Ok(Auth {
        account: row.account,
        grant: Grant::Oauth {
            session: proved.session,
            scopes: Permissions::new(row.scope),
        },
    })
}

/// Checks an app password session's token.
fn session_auth(app: &App, authorization: &str, needs: Needs) -> Result<Auth, Failure> {
    let Some(bearer) = bearer(authorization) else {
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
    if exp <= unix_secs() && needs != Needs::RefreshAnyAge {
        return Err(auth_failure(400, "ExpiredToken", "Token has expired"));
    }
    if !text(&claims, "scope").is_some_and(|s| scopes.contains(&s)) {
        return Err(bad_scope());
    }
    let did = text(&claims, "sub").ok_or_else(bad)?;
    let account = app.store.account(did)?.ok_or_else(bad)?;
    let grant = match needs {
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
            Grant::AppPassword {
                privileged: text(&claims, "scope") == Some("com.atproto.appPassPrivileged"),
                key: key.to_owned(),
            }
        }
        _ => Grant::Refresh {
            id: text(&claims, "jti").ok_or_else(bad)?.to_owned(),
        },
    };
    Ok(Auth { account, grant })
}

/// A refusal of a service token, in the reference's words: 401 with a
/// reason.
fn bad_service_token(error: &'static str, message: &'static str) -> Failure {
    auth_failure(401, error, message)
}

/// The account a service token says it is from, which must be one hosted
/// here.
fn issuer(app: &App, claims: &Value) -> Result<Account, Failure> {
    let iss =
        text(claims, "iss").ok_or_else(|| bad_service_token("BadJwtIss", "jwt has no issuer"))?;
    app.store
        .account(iss)?
        .ok_or_else(|| bad_service_token("BadJwtIss", "the issuer has no account here"))
}

/// The key the signature of a service token has to be checked with: that of
/// the account it says it is from.
fn issuer_key(app: &App, bearer: &str) -> Result<PublicKey, Failure> {
    let claims = token::claims_unchecked(bearer)
        .and_then(|claims| from_json(&claims).ok())
        .ok_or_else(|| bad_service_token("BadJwt", "poorly formatted jwt"))?;
    app.store
        .service_token_key(&issuer(app, &claims)?)?
        .ok_or_else(|| bad_service_token("BadJwtIss", "missing or bad key in did doc"))
}

/// What a service token says, once its signature has been checked with
/// `key`, from [`issuer_key`].
fn signed_claims(bearer: &str, key: &PublicKey) -> Result<Value, Failure> {
    let claims = token::verify_service(bearer, key).map_err(|e| match e {
        token::TokenError::Malformed => bad_service_token("BadJwt", "poorly formatted jwt"),
        token::TokenError::BadSignature => {
            bad_service_token("BadJwtSignature", "jwt signature does not match jwt issuer")
        }
    })?;
    from_json(&claims).map_err(|_| bad_service_token("BadJwt", "poorly formatted jwt"))
}

/// Checks what a service token says, as the reference does for an upload
/// from another service: that it is for this server, for this method, and
/// not expired. The account it names, whose key it was signed with, is the
/// one the request is from.
fn service_auth(app: &App, claims: &Value, nsid: &str) -> Result<Auth, Failure> {
    let refused = bad_service_token;
    let account = issuer(app, claims)?;
    let exp = number(claims, "exp").ok_or_else(|| refused("BadJwt", "jwt has no expiry"))?;
    if exp <= unix_secs() {
        return Err(refused("JwtExpired", "jwt expired"));
    }
    if text(claims, "aud") != Some(app.did.as_str()) {
        return Err(refused(
            "BadJwtAudience",
            "jwt audience does not match service did",
        ));
    }
    if text(claims, "lxm") != Some(nsid) {
        return Err(refused(
            "BadJwtLexiconMethod",
            "bad jwt lexicon method (\"lxm\")",
        ));
    }
    // Made by `getServiceAuth` for a session, it names that session, or for
    // an app password its key, and is good only while that is: ending one
    // ends at once what it opened, an upload's token included.
    let grant = if let Some(session) = text(claims, OAUTH_SESSION) {
        let ended = || refused("BadJwt", "the session the token was made for has ended");
        let session = SessionId::parse(session).ok_or_else(ended)?;
        let row = app
            .store
            .oauth_session(session.as_bytes())?
            .filter(|row| row.account.did == account.did)
            .ok_or_else(ended)?;
        let now = app.oauth.time(&app.store)?;
        if row.expires <= now {
            return Err(ended());
        }
        Grant::Oauth {
            session,
            scopes: Permissions::new(row.scope),
        }
    } else {
        let key = text(claims, "appKey").ok_or_else(|| {
            refused(
                "BadJwt",
                "the token was not made here for a signed-in session",
            )
        })?;
        if !app.store.has_app_password_key(&account, key)? {
            return Err(refused(
                "BadJwt",
                "the app password the token was made for has been revoked",
            ));
        }
        Grant::AppPassword {
            privileged: false,
            key: key.to_owned(),
        }
    };
    Ok(Auth { account, grant })
}

/// The claim that names the OAuth session a service token for this server
/// was made for.
pub(super) const OAUTH_SESSION: &str = "oauthSession";

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::super::procedure::{LIST_APP_PASSWORDS, PROCEDURES, REVOKE_APP_PASSWORD, SIGNED_IN};
    use super::{Auth, Grant, Needs, Permissions, SessionId};
    use solarpds_drisl::Cid;
    use solarpds_store::Account;
    use solarpds_syntax::Tid;

    /// Someone signed in with this.
    fn with(grant: Grant) -> Auth {
        let cid = Cid::of_drisl(b"");
        Auth {
            account: Account {
                id: 1,
                did: "did:plc:oooooooooooooooooooooooo".into(),
                commit: cid,
                rev: Tid::from_parts(1, 1).unwrap(),
                data: cid,
                handle: None,
            },
            grant,
        }
    }

    /// An app someone let do this.
    fn app(scope: &str) -> Auth {
        with(Grant::Oauth {
            session: SessionId::from_bytes([7; 16]),
            scopes: Permissions::new(scope.into()),
        })
    }

    /// The methods this server answers itself that take an access token.
    fn methods() -> Vec<&'static str> {
        PROCEDURES
            .iter()
            .filter(|(_, _, needs)| matches!(needs, Needs::Access | Needs::AccessOrService))
            .map(|(name, ..)| *name)
            .chain(SIGNED_IN.iter().map(|(name, _)| *name))
            .collect()
    }

    /// What each needs of an app before its query or its body is looked at,
    /// or nothing. A method added to the server fails the tests below until
    /// it is here and in [`Auth::may_ask`].
    const NEEDS: [(&str, Option<&str>); 9] = [
        (
            "com.atproto.repo.createRecord",
            Some("repo:*?action=create"),
        ),
        ("com.atproto.repo.putRecord", Some("repo:*?action=create")),
        (
            "com.atproto.repo.deleteRecord",
            Some("repo:*?action=delete"),
        ),
        ("com.atproto.repo.applyWrites", Some("repo:*?action=create")),
        ("com.atproto.repo.uploadBlob", Some("blob:image/png")),
        (
            "app.bsky.actor.putPreferences",
            Some("rpc:app.bsky.actor.putPreferences?aud=did:web:api.bsky.app%23bsky_appview"),
        ),
        ("com.atproto.server.getSession", None),
        (
            "app.bsky.actor.getPreferences",
            Some("rpc:app.bsky.actor.getPreferences?aud=did:web:api.bsky.app%23bsky_appview"),
        ),
        ("com.atproto.server.getServiceAuth", None),
    ];

    /// Those that no app may ask, whatever it was let do.
    const FOR_NO_APP: [&str; 2] = [LIST_APP_PASSWORDS, REVOKE_APP_PASSWORD];

    #[test]
    fn every_method_that_takes_a_token_says_what_an_app_needs_for_it() {
        let mut listed: Vec<&str> = NEEDS.iter().map(|(name, _)| *name).collect();
        listed.extend(FOR_NO_APP);
        let mut there = methods();
        listed.sort_unstable();
        there.sort_unstable();
        assert_eq!(listed, there);
        for (nsid, needs) in NEEDS {
            let nothing = app("atproto").may_ask(nsid, Some("image/png"));
            let Some(needs) = needs else {
                assert!(nothing.is_ok(), "{nsid}");
                continue;
            };
            let refused = nothing.unwrap_err();
            assert_eq!((refused.status, refused.error), (403, "ScopeMissingError"));
            assert_eq!(
                refused.message,
                format!("Missing required scope \"{needs}\""),
                "{nsid}"
            );
            // What it is told to ask for is enough, and what every other
            // method needs is not. The writes to a repo are told apart when
            // the body has said what they are.
            for (_, scope) in NEEDS {
                let Some(scope) = scope else { continue };
                let writes = |scope: &str| scope.starts_with("repo:");
                let enough = scope == needs || (writes(scope) && writes(needs));
                let asked = app(&format!("atproto {scope}")).may_ask(nsid, Some("image/png"));
                assert_eq!(asked.is_ok(), enough, "{nsid} with {scope}");
            }
            assert!(
                app("atproto transition:generic")
                    .may_ask(nsid, Some("image/png"))
                    .is_ok(),
                "{nsid}"
            );
        }
    }

    #[test]
    fn a_method_without_a_line_is_refused_an_app_and_an_app_password() {
        let all = "atproto transition:generic repo:* blob:*/* rpc:*?aud=did:web:api.bsky.app%23bsky_appview";
        for nsid in [
            "com.atproto.server.refreshSession",
            "com.atproto.server.deleteSession",
            "com.atproto.repo.importRepo",
            LIST_APP_PASSWORDS,
            REVOKE_APP_PASSWORD,
        ] {
            let refused = app(all).may_ask(nsid, None).unwrap_err();
            assert_eq!(
                (refused.status, refused.error),
                (403, "Forbidden"),
                "{nsid}"
            );
        }
        let phone = with(Grant::AppPassword {
            privileged: false,
            key: "key".into(),
        });
        for nsid in methods() {
            assert!(phone.may_ask(nsid, None).is_ok(), "{nsid}");
        }
        // It is told what is done instead, as whoever asks for one of these is.
        let refresh = with(Grant::Refresh { id: "x".into() });
        for nsid in [
            "com.atproto.repo.importRepo",
            "com.atproto.server.activateAccount",
            "com.atproto.server.somethingNew",
        ] {
            for who in [&phone, &refresh] {
                let refused = who.may_ask(nsid, None).unwrap_err();
                assert_eq!(
                    (refused.status, refused.error),
                    (501, "MethodNotImplemented"),
                    "{nsid}"
                );
            }
        }
        for nsid in [
            "com.atproto.server.refreshSession",
            "com.atproto.server.deleteSession",
        ] {
            assert!(refresh.may_ask(nsid, None).is_ok(), "{nsid}");
            assert!(phone.may_ask(nsid, None).is_err(), "{nsid}");
        }
        for nsid in methods() {
            assert!(refresh.may_ask(nsid, None).is_err(), "{nsid}");
        }
    }
}
