//! Who a stranger is: what somebody brought who has no session here, checked.
//!
//! There are two kinds of it.
//!
//! - A **credential** is an authority's leave to read one of its spaces, and
//!   is shown to every server that has a repo in it. [`reader`] checks it
//!   for one repo, and [`host_reader`] for what only the space's host has.
//! - A **service token** is another server's word that it speaks for one of
//!   its accounts, for one method. [`repo_notice`] and [`revocation_notice`]
//!   check it for the two methods that take one.
//!
//! Each check goes from what costs nothing to what costs a look-up, and an
//! answer tells nobody more than they have shown a right to. So whether an
//! account here has anything in a space is not looked at before all that can
//! be said against a credential has been: a forged one gets the same answer,
//! after the same work, for a repo that is there and for one that is not.
//!
//! All of them are asked with the store free, since they may ask another
//! server.

use super::identities::{Unsigned, signed};
use super::memory::{Counts, NotOnce, Shown, Single, Unlisted, Used, joined};
use super::{Call, Caller, Failure, Office, SpaceHeaders};
use crate::oauth::{Memory, gate, hold};
use crate::respond::auth::auth_failure;
use crate::respond::{App, Auth, Credentials, named};
use solarpds_drisl::{Value, from_json};
use solarpds_repo::PublicKey;
use solarpds_repo::token::{from_base64url, verify_service_either};
use solarpds_space::{
    Access, CLOCK_SKEW_SECS, CredentialUse, Decision, Kind, MAX_TOKEN_LEN, Member, Policy, Token,
};
use solarpds_store::Account;
use solarpds_store::space::Hosted;
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::sync::{Mutex, MutexGuard};

/// Who reads a repo.
#[derive(Debug)]
pub(crate) enum Reader<'c> {
    /// The account whose repo it is, by a session. What the person agreed to
    /// is still to be looked at.
    Account(&'c Auth),
    /// Someone the space's authority let in. This is the account whose repo
    /// they read.
    Syncer(Account),
}

impl Reader<'_> {
    /// The account whose repo is read.
    pub(crate) fn account(&self) -> &Account {
        match self {
            Reader::Account(auth) => &auth.account,
            Reader::Syncer(account) => account,
        }
    }
}

/// Who asks for the repo of `repo` in `space`: the account itself, or anyone
/// with a credential for the space that they show to this account.
///
/// Nothing is said of whether there is such a repo, nor of what the account's
/// own session may do.
pub(crate) fn reader<'c>(
    office: Office<'_>,
    call: &Call,
    caller: &'c Caller,
    space: SpaceRef<'_>,
    repo: Did<'_>,
) -> Result<Reader<'c>, Failure> {
    match caller {
        Caller::Account(auth) if auth.account.did == repo.as_str() => Ok(Reader::Account(auth)),
        // Whether someone else has a repo there is not theirs to know.
        Caller::Account(_) => Err(no_repo(repo)),
        Caller::Stranger => {
            credential(office, call, space, repo, &|| no_repo(repo)).map(Reader::Syncer)
        }
    }
}

/// Checks a credential for `space` that is shown to the space's authority,
/// whose account here it gives.
pub(crate) fn host_reader(
    office: Office<'_>,
    call: &Call,
    space: SpaceRef<'_>,
) -> Result<Account, Failure> {
    credential(office, call, space, space.authority(), &no_space)
}

/// The refusal of a repo that is not here, whether its account is not or it
/// has none.
pub(super) fn no_repo(did: Did<'_>) -> Failure {
    named(
        "RepoNotFound",
        format!("Could not find repo for DID: {did}"),
    )
}

/// The refusal of a space that is not here.
pub(crate) fn no_space() -> Failure {
    named("SpaceNotFound", "Space not found".into())
}

/// The refusal of a token, by the reference's name for what is wrong.
fn refused(error: &'static str, message: &'static str) -> Failure {
    auth_failure(401, error, message)
}

/// Checks a credential for `space` that is shown to `audience`, and gives the
/// account here that this is, or `nobody` if there is none.
fn credential(
    office: Office<'_>,
    call: &Call,
    space: SpaceRef<'_>,
    audience: Did<'_>,
    nobody: &dyn Fn() -> Failure,
) -> Result<Account, Failure> {
    let memory = office.memory;
    let Headers { jwt, used } = Headers::of(call)?;
    let hash = joined(&[
        used.authorization,
        used.audience,
        used.signature_input,
        used.signature,
    ]);
    let (now_ms, now_secs) = (memory.now_ms(), memory.spaces.now_secs());
    let kept = hold(&memory.spaces.uses).find(&hash, now_ms, now_secs);
    let (shown, token) = match kept {
        Some(shown) => (shown, None),
        None => {
            #[cfg(test)]
            memory
                .spaces
                .checks
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let token = held(memory, jwt, &used, now_secs)?;
            let shown = Shown {
                space: token.sub.clone(),
                audience: used.audience.trim().into(),
                jti: token.jti.clone(),
                exp: token.exp,
            };
            (shown, Some(token))
        }
    };

    // From here on both are asked the same.
    if shown.space != space.as_str() {
        return Err(named(
            "InvalidCredential",
            "Credential is not scoped to this space".into(),
        ));
    }
    if shown.audience != audience.as_str() {
        return Err(refused(
            "BadSpaceAudience",
            "space audience does not match the request",
        ));
    }
    let app = office.app();
    let account = available(&app, audience, nobody)?;
    let Some(token) = token else {
        still_good(office, &app, space, &shown.jti)?;
        return Ok(account);
    };
    drop(app);

    // Only somebody who holds a credential for this very space and this very
    // account has this server ask who made it.
    let mut errand = office.errand(call);
    let authority = space.authority();
    let good = |key: &_| token.signed_by(key).is_ok();
    signed(office, &mut errand, authority, token.iat, &good)
        .map_err(|why| not_signed(why, "BadJwtIss"))?;
    drop(errand);
    // That may have taken a while, and the account may be gone since.
    let app = office.app();
    let account = available(&app, audience, nobody)?;
    still_good(office, &app, space, &shown.jti)?;
    drop(app);
    hold(&memory.spaces.uses).keep(hash, shown, now_ms);
    Ok(account)
}

/// The headers a credential comes with.
struct Headers<'c> {
    /// The credential.
    jwt: &'c str,
    /// The four headers, with nothing for one that is not there.
    used: CredentialUse<'c>,
}

impl<'c> Headers<'c> {
    /// Those of a request, if it has a credential.
    fn of(call: &'c Call) -> Result<Headers<'c>, Failure> {
        let Credentials::Header(authorization) = &call.credentials else {
            return Err(refused("MissingJwt", "missing space credential"));
        };
        let jwt = one_token(authorization, "atproto-space-credential")?
            .ok_or_else(|| refused("MissingJwt", "missing space credential"))?;
        let SpaceHeaders {
            audience,
            signature_input,
            signature,
            ..
        } = &call.headers;
        Ok(Headers {
            jwt,
            used: CredentialUse {
                authorization,
                audience: audience.as_deref().unwrap_or_default(),
                signature_input: signature_input.as_deref().unwrap_or_default(),
                signature: signature.as_deref().unwrap_or_default(),
            },
        })
    }
}

/// The token in an `Authorization` header of this scheme, or `None` if it is
/// of another. One that came more than once is all of them with commas
/// between, and so has more than the two parts there are.
fn one_token<'h>(authorization: &'h str, scheme: &str) -> Result<Option<&'h str>, Failure> {
    let authorization = authorization.trim();
    if authorization.is_empty() {
        return Ok(None);
    }
    let mut parts = authorization.split(' ');
    let (Some(given), Some(token), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(auth_failure(
            400,
            "InvalidToken",
            "Malformed authorization header",
        ));
    };
    Ok(given.eq_ignore_ascii_case(scheme).then_some(token))
}

/// What to hold while a token is taken apart, if it is a long one: ten
/// kilobytes of JSON can come to some hundreds in small pieces, and anyone can
/// send them from many connections at once.
pub(super) fn one_at_a_time<'m>(memory: &'m Memory, jwt: &str) -> Option<MutexGuard<'m, ()>> {
    (jwt.len() > 1024).then(|| hold(&memory.parsing))
}

/// Checks all that a credential and the signature of the request say for
/// themselves: that it is one, that its time is now, and that whoever sent it
/// holds the key it names. That it is from whom it says is not known by that.
fn held<'c>(
    memory: &Memory,
    jwt: &'c str,
    used: &CredentialUse<'_>,
    now_secs: u64,
) -> Result<Token<'c>, Failure> {
    let parsing = one_at_a_time(memory, jwt);
    let token = Token::read(Kind::Credential, jwt)
        .and_then(|token| token.in_time(now_secs).map(|()| token))
        .map_err(|why| Failure::new(401, why.code(), why.to_string()))?;
    drop(parsing);
    let key = token
        .cnf
        .as_ref()
        .ok_or_else(|| refused("BadJwtCnf", "The token does not name a key."))?;
    used.check(key, gate::verify)
        .map_err(|why| Failure::new(401, "BadSpaceSignature", why.to_string()))?;
    Ok(token)
}

/// The account `did`, if it is here and active, in the words the public reads
/// have for one that is not.
pub(super) fn available(
    app: &App,
    did: Did<'_>,
    nobody: &dyn Fn() -> Failure,
) -> Result<Account, Failure> {
    let store = app.store();
    let account = store.account(did.as_str())?.ok_or_else(nobody)?;
    if store.account_status(&account)?.is_some() {
        return Err(named(
            "RepoDeactivated",
            format!("Repo has been deactivated: {did}"),
        ));
    }
    Ok(account)
}

/// Checks that a credential has not been taken back, by what is written down
/// and by what could not be.
fn still_good(
    office: Office<'_>,
    app: &App,
    space: SpaceRef<'_>,
    jti: &str,
) -> Result<(), Failure> {
    let memory = office.memory;
    let space = space.as_str();
    if memory.spaces.is_revoked(space, jti, memory.now_ms())
        || app.store().space_is_revoked(space, jti)?
    {
        return Err(refused(
            "CredentialRevoked",
            "space credential has been revoked",
        ));
    }
    Ok(())
}

/// What a signature that is no good comes to, on a token that has to be from
/// whom it says. `nobody` is the name of the refusal where there is no such
/// issuer, or none with a key: the reference has one for each kind of token.
fn not_signed(why: Unsigned, nobody: &'static str) -> Failure {
    match why {
        Unsigned::Nobody => refused(
            nobody,
            "The token's issuer has no DID document with a key to check it with.",
        ),
        Unsigned::Not => refused(
            "BadJwtSignature",
            "The token's signature is not its issuer's.",
        ),
        Unsigned::NotNow(failure) => failure,
    }
}

/// Refuses a token that is good once if it was used, or may have been, or if
/// too many are remembered of whoever made it. It is asked once the token is
/// known to be good, and uses nothing up: that is for when it has got its
/// reader something. `known` says whether they are known in the space.
pub(super) fn unused(office: Office<'_>, used: &Used<'_>, known: bool) -> Result<(), Failure> {
    let memory = office.memory;
    let name = match used.kind {
        Single::Delegation => "InvalidDelegationToken",
        Single::Attestation => "InvalidClientAttestation",
    };
    memory
        .spaces
        .is_unused(used, known, memory.now_ms())
        .map_err(|why| match why {
            NotOnce::Again => named(name, "The token has been used, and is good once.".into()),
            NotOnce::Perhaps => named(
                name,
                "The token may have been used before this server started: make a new one.".into(),
            ),
            NotOnce::TooLong => named(name, "The token lives for longer than it may.".into()),
            NotOnce::TooMany => Failure::new(
                429,
                "RateLimitExceeded",
                "too many tokens have come from whoever made this one: try again in a few minutes",
            ),
        })
}

/// How long a service token may still have to live, in seconds. Its maker has
/// no need of more than a minute.
const MAX_SERVICE_SECS: u64 = 3600;

/// How far ahead of the time a repo's revision may be, in microseconds.
const MAX_AHEAD_MICROS: u64 = 5 * 60 * 1_000_000;

/// The kinds of token that are never a service token.
const OTHER_KINDS: [&str; 8] = [
    "at+jwt",
    "refresh+jwt",
    crate::moving::KINDS[0],
    crate::moving::KINDS[1],
    "dpop+jwt",
    "atproto-space-delegation+jwt",
    "atproto-space-credential+jwt",
    "atproto-client-attestation+jwt",
];

/// A service token that was read. Nothing it says is so until its signature
/// has been checked.
pub(crate) struct ServiceToken<'t> {
    /// The token.
    jwt: &'t str,
    /// Who made it: a DID, which may have a `#` and the name of a service.
    pub iss: String,
    /// Whom it is for.
    pub aud: Option<String>,
    /// When it was made, in seconds, if it says.
    iat: Option<u64>,
}

impl<'t> ServiceToken<'t> {
    /// The token a request for this method came with, with all that can be told
    /// from it alone: that it is one, for this method and for now.
    pub(crate) fn of(
        memory: &Memory,
        credentials: &'t Credentials,
        method: &str,
    ) -> Result<ServiceToken<'t>, Failure> {
        let now_secs = memory.spaces.now_secs();
        let missing = || refused("MissingJwt", "missing jwt");
        let Credentials::Header(authorization) = credentials else {
            return Err(missing());
        };
        let jwt = one_token(authorization, "bearer")?.ok_or_else(missing)?;
        let malformed = || refused("BadJwt", "poorly formatted jwt");
        let mut parts = jwt.split('.');
        let (Some(header), Some(claims), Some(_), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(malformed());
        };
        if jwt.len() > MAX_TOKEN_LEN {
            return Err(malformed());
        }
        let _parsing = one_at_a_time(memory, jwt);
        let read = |part| match from_json(&from_base64url(part)?) {
            Ok(object @ Value::Map(_)) => Some(object),
            _ => None,
        };
        let header = read(header).ok_or_else(malformed)?;
        match header.get("typ") {
            Some(Value::Text(typ)) if OTHER_KINDS.contains(&typ.as_str()) => {
                return Err(refused("BadJwtType", "The token is of another type."));
            }
            Some(Value::Text(_)) | None => {}
            Some(_) => return Err(malformed()),
        }
        let claims = read(claims).ok_or_else(malformed)?;
        let text = |name: &str| match claims.get(name) {
            Some(Value::Text(text)) => Some(text.as_str()),
            _ => None,
        };
        let time = |name: &str| match claims.get(name) {
            Some(Value::Int(secs)) => u64::try_from(*secs).ok(),
            _ => None,
        };
        // The part of a method's name that is a domain may be in capitals. No
        // sender writes it so, and the reference would not take it.
        if text("lxm") != Some(method) {
            return Err(refused(
                "BadJwtLexiconMethod",
                "bad jwt lexicon method (\"lxm\")",
            ));
        }
        let exp = time("exp").ok_or_else(malformed)?;
        if now_secs.saturating_sub(CLOCK_SKEW_SECS) >= exp {
            return Err(refused("JwtExpired", "jwt expired"));
        }
        if exp > now_secs.saturating_add(CLOCK_SKEW_SECS + MAX_SERVICE_SECS) {
            return Err(refused("BadJwt", "The token lives for longer than it may."));
        }
        let iss = text("iss")
            .filter(|iss| Did::new(iss.split('#').next().unwrap_or_default()).is_ok())
            .ok_or_else(|| refused("BadJwtIss", "jwt iss is not a valid did"))?;
        Ok(ServiceToken {
            jwt,
            iss: iss.into(),
            aud: text("aud").map(str::to_owned),
            iat: time("iat"),
        })
    }

    /// Whether it was signed with this key. Of the two signatures there are for
    /// each, both are good: a token is not kept, and one made elsewhere may have
    /// either.
    pub(crate) fn is_by(&self, key: &PublicKey) -> bool {
        verify_service_either(self.jwt, key).is_ok()
    }

    /// Checks that `iss` signed it, whose DID the token has as its issuer.
    /// Nobody who has sent as many as they may costs a look-up, and none is
    /// counted that is not theirs.
    fn check(
        &self,
        office: Office<'_>,
        call: &Call,
        iss: Did<'_>,
        counts: &Mutex<Counts>,
    ) -> Result<(), Failure> {
        let wait = hold(counts).wait(iss.as_str(), office.memory.now_ms());
        if let Some(wait) = wait {
            return Err(too_many(wait));
        }
        let mut errand = office.errand(call);
        let good = |key: &_| self.is_by(key);
        signed(office, &mut errand, iss, self.iat, &good)
            .map_err(|why| not_signed(why, "AuthenticationRequired"))
    }
}

/// The refusal of one notice more than there may be, until this many seconds
/// from now.
fn too_many(wait: u64) -> Failure {
    Failure::new(
        429,
        "RateLimitExceeded",
        "too many notices have come: try again later",
    )
    .after(wait)
}

/// Checks what the service token of a request says for itself, for a notice
/// whose body is not one: whoever has no such token hears that first.
pub(crate) fn is_notice(office: Office<'_>, call: &Call) -> Result<(), Failure> {
    ServiceToken::of(office.memory, &call.credentials, call.name).map(drop)
}

/// The refusal of a notice that is signed for something else than it says.
fn forbidden(message: &'static str) -> Failure {
    Failure::new(403, "Forbidden", message)
}

/// The refusal of a notice for a space whose authority's account is not active
/// here, whether there is or was such a space or not. The account may be on its
/// way to another server, or there already, and whoever sent this went by an
/// old document. They are asked to come back, and will have looked it up again
/// by then. Taken here, their word would be lost.
pub(super) fn not_active() -> Failure {
    Failure::new(
        503,
        "ServiceUnavailable",
        "the account whose space this is is not active here: look up where it is, or try again \
         later",
    )
}

/// Another server's word that a repo of an account of its own has a new
/// revision, checked as far as it goes without the space.
///
/// Every refusal that comes after this is [`no_space`], in the same words
/// whatever the reason. Whoever sent it has shown only that they have an
/// account somewhere, and is not to learn from it which spaces an account here
/// keeps.
#[derive(Debug)]
pub(crate) struct RepoNotice {
    /// The space, if this is its host or was. It is as it stood when the
    /// notice was counted.
    pub hosted: Option<Hosted>,
    /// What the writer may do there, if they are on its list of members.
    pub member: Option<Member>,
}

/// Checks the service token of a `notifyRepoUpdate`, which has to be from
/// `repo` and for the host of `space`, and counts it. The authority's account
/// has to be active.
pub(crate) fn repo_notice(
    office: Office<'_>,
    call: &Call,
    space: SpaceRef<'_>,
    repo: Did<'_>,
    rev: Tid,
) -> Result<RepoNotice, Failure> {
    let memory = office.memory;
    let now_secs = memory.spaces.now_secs();
    let token = ServiceToken::of(memory, &call.credentials, call.name)?;
    if token.iss != repo.as_str() {
        return Err(forbidden("Notification iss does not match the repo"));
    }
    let authority = space.authority();
    // The proposal has the first of the two, and the reference sends the
    // second.
    let rest = token.aud.as_deref().unwrap_or_default();
    if !matches!(
        rest.strip_prefix(authority.as_str()),
        Some("" | "#atproto_pds")
    ) {
        return Err(forbidden(
            "Notification aud does not match the space authority",
        ));
    }
    let here = office.app().store().account(authority.as_str())?;
    let here = here.ok_or_else(no_space)?;
    let latest = now_secs.saturating_mul(1_000_000) + MAX_AHEAD_MICROS;
    if rev.timestamp_micros() > latest {
        return Err(named("FutureRev", "Repo revision is in the future".into()));
    }
    let counts = &memory.spaces.writes;
    token.check(office, call, repo, counts)?;

    let app = office.app();
    let store = app.store();
    let active = store.account_status(&here)?.is_none();
    let hosted = store.hosted_space(space)?;
    let (member, writes) = match &hosted {
        Some(hosted) => {
            let member = store.space_member(hosted, repo)?;
            // Whoever wrote there and may no longer is a stranger again, or they
            // would learn by having more room that the space is here. What an
            // app says of them is not known yet.
            let may = |policy: &Policy| policy.may(authority, Some(repo), member, Access::Write);
            let open = hosted.policy().map_or(Decision::No, may) != Decision::No;
            (member, open && store.space_is_writer(hosted, repo)?)
        }
        None => (None, false),
    };
    drop(app);
    let (mut counts, now_ms) = (hold(counts), memory.now_ms());
    // Whoever is on the list and may not write is a stranger to this, or they
    // would learn from having more room that they are on it. And a space that
    // is not here is counted as one that is.
    let wait = if member.is_some_and(|member| member.write) {
        counts.count(repo.as_str(), None, now_ms);
        None
    } else {
        let sent = Unlisted {
            issuer: repo.as_str(),
            space: space.as_str(),
            writes,
            from: call.from,
        };
        counts.count_unlisted(&sent, now_ms)
    };
    drop(counts);
    if let Some(wait) = wait {
        return Err(too_many(wait));
    }
    if !active {
        return Err(not_active());
    }
    Ok(RepoNotice { hosted, member })
}

/// Checks the service token of a `notifyCredentialsRevoked`, which has to be
/// from the authority of `space` and for an account here, active or not, and
/// counts it. Returns whether anybody here has a repo in the space. That does
/// not have to be the one it was sent to: a credential opens every repo of a
/// space.
pub(crate) fn revocation_notice(
    office: Office<'_>,
    call: &Call,
    space: SpaceRef<'_>,
) -> Result<bool, Failure> {
    let memory = office.memory;
    let token = ServiceToken::of(memory, &call.credentials, call.name)?;
    let authority = space.authority();
    if token.iss != authority.as_str() {
        return Err(forbidden("Revocation issuer is not the space authority"));
    }
    let account = match token.aud.as_deref() {
        Some(aud) => office.app().store().account(aud)?,
        None => None,
    };
    if account.is_none() {
        return Err(forbidden(
            "Revocation audience does not match a repo hosted here",
        ));
    }
    let counts = &memory.spaces.revocations;
    token.check(office, call, authority, counts)?;

    let has_repo = office.app().store().space_has_repo(space.as_str())?;
    let stranger = (!has_repo).then_some(space.as_str());
    let (mut counts, now_ms) = (hold(counts), memory.now_ms());
    if !counts.count(authority.as_str(), stranger, now_ms) {
        let wait = counts.wait_of_strangers(space.as_str(), now_ms);
        return Err(too_many(wait.unwrap_or(1)));
    }
    Ok(has_repo)
}

#[cfg(test)]
#[path = "caller_tests.rs"]
pub(super) mod tests;
