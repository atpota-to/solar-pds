//! What an app asks for itself, with no person looking on: to have a
//! request taken in before it sends someone here (`/oauth/par`), to have a
//! code or a refresh token exchanged for tokens (`/oauth/token`), and to
//! have a session ended (`/oauth/revoke`).
//!
//! The rules are in `solarpds-oauth`: [`Client::check`] and
//! [`AuthorizationRequest`] have those of a request, and
//! [`solarpds_oauth::session`] those of a token. Here they are asked in an
//! order in which a stranger can cost little, and what they say is done.
//!
//! One answer is worth more care than the rest. A client told
//! `invalid_grant` forgets that it was signed in, for good. So it is said
//! only of a code or a session that is over or was never this client's, and
//! not because something could not be read, or is busy, or was written
//! wrong.
//!
//! [`Client::check`]: solarpds_oauth::client::Client::check

use super::outside::Errand;
use super::{
    Call, Fault, Memory, Office, Proofs, clients, gate, hold, sets, unix_micros, unix_secs,
};
use crate::respond::{Body, Response};
use solarpds_drisl::json_string;
use solarpds_oauth::assertion::{self, Assertion, AssertionError, Sender};
use solarpds_oauth::dpop::{self, Proof, Replays, UseError};
use solarpds_oauth::jwk::Key;
use solarpds_oauth::jwt::JwtError;
use solarpds_oauth::params::{AuthorizationRequest, BodyKind, Params, Prompt, ResponseMode};
use solarpds_oauth::request::{
    Asked, ClientKey, MAX_AUTHORIZE, REQUEST_SECS, Request, authorize_len,
};
use solarpds_oauth::scope;
use solarpds_oauth::session::{
    self, CodeBrought, Grant, Look, RefreshBrought, Row, Verdict, judge_code, judge_refresh,
};
use solarpds_oauth::tokens::{Access, SessionId};
use solarpds_store::{Change, OauthSession};
use std::sync::Mutex;

/// The most assertions remembered of all clients, and of any one. A client
/// makes one for each request it pushes, and one for each of its people
/// whenever their access token runs out, which is every 25 minutes. There
/// are two such lists: see [`use_once`].
const ASSERTIONS: (usize, usize) = (512, 64);

/// No assertions used yet, in either list.
pub(super) fn assertions(key: &[u8; 32]) -> Replays {
    Replays::new(key, ASSERTIONS.0, ASSERTIONS.1)
}

/// Takes in a request, and answers with what the app is to send the person
/// here with.
pub(super) fn push(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    finish(office, 201, pushed(office, call, body))
}

/// Exchanges a code or a refresh token.
pub(super) fn token(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    finish(office, 200, exchanged(office, call, body))
}

/// Ends the session a token is of. The answer does not say whether there was
/// one, as RFC 7009 has it.
pub(super) fn revoke(office: Office<'_>, call: &Call, body: &[u8]) -> Response {
    let done = revoked(office, call, body).map(|()| b"{}".to_vec());
    finish(office, 200, done)
}

/// Answers what the store could not be had for.
pub(super) fn no_store(office: Office<'_>, why: solarpds_store::Error) -> Response {
    let fault = Fault::from(why);
    finish(office, 200, Err(fault))
}

/// Answers a body that was too large to read.
pub(super) fn too_large(office: Office<'_>) -> Response {
    let fault = Fault::new(413, "invalid_request", "the body is over 32 KiB");
    finish(office, 413, Err(fault))
}

/// The answer to any of these, as OAuth writes one. Every one has a new
/// nonce, whether or not the request had a proof: a client that is told one
/// in time saves itself a request.
fn finish(office: Office<'_>, status: u16, answer: Result<Vec<u8>, Fault>) -> Response {
    let mut headers = vec![
        ("content-type", "application/json".into()),
        ("access-control-allow-origin", "*".into()),
        ("cache-control", "no-store".into()),
        ("pragma", "no-cache".into()),
    ];
    let (status, body) = match answer {
        Ok(body) => (status, body),
        Err(fault) => {
            if fault.code == "invalid_dpop_proof" {
                let challenge = super::challenge(fault.code, &fault.description);
                headers.push(("www-authenticate", challenge.into()));
            }
            if let Some(seconds) = super::wait(fault.status) {
                headers.push(("retry-after", seconds.into()));
            }
            let mut body = b"{\"error\":".to_vec();
            json_string(fault.code, &mut body);
            body.extend_from_slice(b",\"error_description\":");
            json_string(&fault.description, &mut body);
            body.push(b'}');
            (fault.status, body)
        }
    };
    let mut response = Response {
        status,
        headers,
        body: Body::Bytes(body),
    };
    office.memory.mark(&mut response);
    response
}

/// Reads a request's body.
fn read(office: Office<'_>, call: &Call, body: &[u8]) -> Result<Params, Fault> {
    let kind = call.content_type.as_deref().and_then(BodyKind::of);
    let kind = kind.ok_or_else(|| {
        Fault::new(
            415,
            "invalid_request",
            "the body must be application/x-www-form-urlencoded or application/json",
        )
    })?;
    let _parsing = (kind == BodyKind::Json).then(|| hold(&office.memory.parsing));
    Ok(Params::read(kind, body)?)
}

/// A parameter there has to be.
fn needed<'p>(params: &'p Params, name: &'static str) -> Result<&'p str, Fault> {
    params
        .get(name)
        .ok_or_else(|| Fault::new(400, "invalid_request", format!("{name} is required")))
}

/// Checks the proof of a request to `path`, if it has one.
fn proof(office: Office<'_>, call: &Call, path: &str) -> Result<Option<Proof>, Fault> {
    let proof = match &call.proofs {
        Proofs::None => return Ok(None),
        Proofs::One(proof) => proof,
        Proofs::Several => return Err(no_proof("there must be one DPoP header")),
    };
    match office.memory.check_proof(proof, "POST", path, None) {
        Ok(proof) => Ok(Some(proof)),
        Err(why @ dpop::ProofError::UseNonce(_)) => {
            Err(Fault::new(400, why.code(), why.to_string()))
        }
        Err(why) => Err(no_proof(why.to_string())),
    }
}

/// The refusal of a proof, or of there being none.
fn no_proof(why: impl Into<std::borrow::Cow<'static, str>>) -> Fault {
    Fault::new(401, "invalid_dpop_proof", why)
}

impl From<AssertionError> for Fault {
    fn from(why: AssertionError) -> Fault {
        let status = match why {
            AssertionError::Clock => 503,
            _ => 400,
        };
        Fault::new(status, why.code(), why.to_string())
    }
}

/// Checks that a request is from whoever has one of `keys`.
fn signed(
    memory: &Memory,
    params: &Params,
    client_id: &str,
    proof: Option<&Proof>,
    keys: &[(String, Key)],
) -> Result<Assertion, AssertionError> {
    let sender = Sender {
        kind: params.get("client_assertion_type").unwrap_or_default(),
        assertion: params
            .get("client_assertion")
            .ok_or(AssertionError::Absent)?,
        client_id,
        proof,
    };
    let now = i64::try_from(unix_secs()).unwrap_or(i64::MAX);
    // One at a time if it is long, as a proof is.
    let _parsing = (sender.assertion.len() > 1024).then(|| hold(&memory.parsing));
    assertion::check(&sender, keys, &memory.origin, now, gate::verify)
}

/// Remembers an assertion that was good, and refuses it if it was used
/// before. `account` is whose session the code or the token is of that it came
/// with, if it came with one.
///
/// What was used before this server started is forgotten, so one made before
/// then is not taken. A client that waited only for the server to come back
/// makes another.
///
/// Anyone can publish documents with keys in them, and a few of them are
/// enough to fill the list of what came with new requests. A list that is full
/// makes room at the cost of whoever has most in it, and in the first that is
/// a client. What comes with a session goes on another as well, which nobody
/// without a session can add to, and there it is an account. What is on the
/// first already is no good with a session either.
fn use_once(
    memory: &Memory,
    client_id: &str,
    assertion: &Assertion,
    account: Option<&str>,
) -> Result<(), Fault> {
    let up_ms = memory.now_ms();
    let began = (unix_micros() / 1000).saturating_sub(up_ms) / 1000;
    if assertion.iat < i64::try_from(began).unwrap_or(i64::MAX) {
        return Err(Fault::later(
            "this server has only just started: sign a new client_assertion",
        ));
    }
    let now = dpop::counter(up_ms);
    let first_use = |list: &Mutex<Replays>, owner: &str| {
        hold(list).first_use(
            now.saturating_add(1),
            now,
            (owner.as_bytes(), client_id.as_bytes()),
            &assertion.jti,
        )
    };
    let used = match (first_use(&memory.assertions, client_id), account) {
        (Ok(()) | Err(UseError::Full), Some(did)) => first_use(&memory.session_assertions, did),
        (used, _) => used,
    };
    used.map_err(|why| match why {
        UseError::Again => AssertionError::Reused.into(),
        UseError::Late | UseError::Full => {
            Fault::later("too many client assertions in the last few minutes")
        }
    })
}

/// Takes in a request: checks all of it, and seals what it came to.
fn pushed(office: Office<'_>, call: &Call, body: &[u8]) -> Result<Vec<u8>, Fault> {
    let memory = office.memory;
    let params = read(office, call, body)?;
    let client_id = params
        .get("client_id")
        .ok_or_else(|| Fault::new(400, "invalid_client", "client_id is required"))?;
    let proof = proof(office, call, "/oauth/par")?;
    let request = AuthorizationRequest::read(&params)?;
    scope::check_list(&request.scope).map_err(sets::NotGranted::from)?;
    let jkt = match (&proof, &request.dpop_jkt) {
        (Some(proof), Some(named)) if proof.jkt != *named => {
            return Err(Fault::new(
                400,
                "invalid_request",
                "dpop_jkt is not the thumbprint of the key that signed the DPoP proof",
            ));
        }
        (Some(proof), _) => Some(proof.jkt.clone()),
        (None, named) => named.clone(),
    };

    let mut errand = Errand::new(memory, call.from);
    let (app, signed) = clients::judged(&mut errand, client_id, |app| {
        let signed = match &app.keys {
            Some(keys) => Some(signed(memory, &params, client_id, proof.as_ref(), keys)?),
            None => None,
        };
        app.client.check(&request)?;
        Ok(signed)
    })?;
    if let Some(signed) = &signed {
        use_once(memory, client_id, signed, None)?;
    }
    // Only to see that it can be done. The page does it again, mostly from
    // memory, and what it shows is what is given.
    sets::grant(&mut errand, &request.scope)?;
    drop(errand);

    // Each has been found in the list above, and a list has no more than can
    // be counted so.
    let scope = Asked::of(&request.scope, &app.client.scope)
        .ok_or_else(|| Fault::ours("a scope an app may ask for is not in its list"))?;
    let request_uri = Request {
        // By how long the server has been up, as the page judges it. The
        // seal is no good after a restart, and the clock may be set between
        // the two.
        expires: (memory.now_ms() / 1000).saturating_add(REQUEST_SECS),
        redirect_uri: request.redirect_uri,
        scope,
        state: request.state,
        fragment: request.response_mode == ResponseMode::Fragment,
        challenge: request.code_challenge,
        jkt,
        client_key: signed.map(|signed| {
            let (x, y) = signed.key.coordinates();
            ClientKey {
                kid: signed.kid,
                x,
                y,
            }
        }),
        login_hint: request.login_hint,
        prompt_none: request.prompt == Some(Prompt::None),
        may_refresh: app.client.refresh,
    }
    .seal(&memory.start, client_id);
    if authorize_len(client_id, &request_uri) > MAX_AUTHORIZE {
        return Err(Fault::new(
            400,
            "invalid_request",
            "the request is too long for the address it has to fit in: ask for less at once",
        ));
    }
    let mut out = b"{\"request_uri\":".to_vec();
    json_string(&request_uri, &mut out);
    out.extend_from_slice(format!(",\"expires_in\":{REQUEST_SECS}}}").as_bytes());
    Ok(out)
}

/// What a client brings to be exchanged.
enum Brought<'a> {
    /// A code, and what has to go with it.
    Code {
        /// Where the client says the code was sent.
        redirect_uri: &'a str,
        /// The secret of the request the code came from.
        verifier: &'a str,
    },
    /// A refresh token of this generation.
    Refresh(u32),
}

/// The refusal of a code or a refresh token that is of no use any more, and
/// the only place that says `invalid_grant`.
fn over(why: &'static str) -> Fault {
    Fault::new(400, "invalid_grant", why)
}

/// What the rules look at in a session.
pub(crate) fn row(session: &OauthSession) -> Row<'_> {
    Row {
        client_id: &session.client_id,
        jkt: session.dpop_jkt.as_deref(),
        redirect_uri: session.redirect_uri.as_deref(),
        challenge: session.challenge.as_deref(),
        refreshes: session.refreshes,
        generation: session.generation,
        brought: session.brought,
        created: session.created,
        refreshed: session.refreshed,
        expires: session.expires,
        key_checked: session.key_checked,
    }
}

/// Remembers that the session's client used this proof, and says whether it
/// had been used before.
fn used_before(memory: &Memory, session: (&str, &SessionId), proof: &Proof) -> Result<bool, Fault> {
    match memory.first_use(session, &proof.jti, proof.counter) {
        Ok(()) => Ok(false),
        Err(UseError::Again) => Ok(true),
        Err(why @ UseError::Late) => Err(Fault::new(400, "use_dpop_nonce", why.to_string())),
        Err(why @ UseError::Full) => {
            Err(Fault::new(429, "temporarily_unavailable", why.to_string()))
        }
    }
}

/// Exchanges a code or a refresh token for tokens.
fn exchanged(office: Office<'_>, call: &Call, body: &[u8]) -> Result<Vec<u8>, Fault> {
    let memory = office.memory;
    let params = read(office, call, body)?;
    let proof =
        proof(office, call, "/oauth/token")?.ok_or_else(|| no_proof("DPoP proof required"))?;
    let client_id = needed(&params, "client_id")?;
    let (session, brought) = match needed(&params, "grant_type")? {
        "authorization_code" => {
            let brought = Brought::Code {
                redirect_uri: needed(&params, "redirect_uri")?,
                verifier: needed(&params, "code_verifier")?,
            };
            let code = needed(&params, "code")?;
            let session = memory.kept.read_code(code).ok_or(over("Invalid code"))?;
            (session, brought)
        }
        "refresh_token" => {
            let token = needed(&params, "refresh_token")?;
            let (session, generation) = memory
                .kept
                .read_refresh(token)
                .ok_or(over("Invalid refresh token"))?;
            (session, Brought::Refresh(generation))
        }
        _ => {
            return Err(Fault::new(
                400,
                "unsupported_grant_type",
                "grant_type must be authorization_code or refresh_token",
            ));
        }
    };

    // The row says who to expect. It is read again before anything is
    // written: others may be at it.
    let gone = || over("the session is over");
    let (there, look_is_due) = {
        let app = office.app();
        let there = app.store().oauth_session(session.as_bytes())?;
        let there = there.ok_or_else(gone)?;
        let hour = memory.hour(app.store())?;
        let due = row(&there).look_is_due(hour, &memory.recall(&session));
        (there, due)
    };
    // Whoever has another key than the session's is refused below for that,
    // whether or not they come again with the same proof. Nothing is
    // remembered of them: a session has room for only so many proofs, and a
    // token that leaked, or a code found in a browser's history, must not be
    // enough to take it from the session's own client.
    let own_key = there.dpop_jkt.as_ref().is_none_or(|jkt| *jkt == proof.jkt);
    let replayed_proof = own_key && used_before(memory, (&there.account.did, &session), &proof)?;
    let mut look = Look::Nothing;
    // Nor is anything fetched for them, or for another client.
    if let (true, Some(key)) = (own_key && there.client_id == client_id, &there.client_key) {
        let kept = Key::from_coordinates(&key.x, &key.y).map_err(Fault::ours)?;
        let keys = [(key.id.clone(), kept)];
        let signed = match signed(memory, &params, client_id, Some(&proof), &keys) {
            // The session's own client, with another of its keys: it has
            // changed keys since the person signed in. Told that its key is
            // no good it would only try again. Told that the token is, it
            // sends the person to sign in, and that session has the new key.
            // This one is left as it is, for the client to have the old key
            // still, or to run out.
            Err(AssertionError::UnknownKey) => {
                return Err(over("the session is tied to another of the client's keys"));
            }
            // The same, if the client gave its new key the old one's name,
            // as many do. Its document says whether it is that.
            Err(AssertionError::Token(JwtError::Signature))
                if matches!(brought, Brought::Refresh(_))
                    && by_a_new_key(memory, call, &params, client_id, &proof) =>
            {
                return Err(over("the session is tied to another of the client's keys"));
            }
            other => other?,
        };
        use_once(memory, client_id, &signed, Some(&there.account.did))?;
        if matches!(brought, Brought::Refresh(_)) && look_is_due {
            look = look_again(memory, call, client_id, &keys);
        }
    }
    drop(there);

    let app = office.app();
    let store = app.store();
    let hour = memory.hour(store)?;
    let awake = store.power()?.state.writes_open();
    let mut verdict = Verdict::Later;
    let there = store.turn(session.as_bytes(), |there| {
        let row = row(there);
        let recall = memory.recall(&session);
        verdict = match brought {
            Brought::Code {
                redirect_uri,
                verifier,
            } => judge_code(
                &row,
                &CodeBrought {
                    client_id,
                    jkt: &proof.jkt,
                    redirect_uri,
                    verifier,
                    replayed_proof,
                },
                awake,
                hour.for_code(&row, &recall),
            ),
            Brought::Refresh(generation) => judge_refresh(
                &row,
                &RefreshBrought {
                    client_id,
                    jkt: &proof.jkt,
                    generation,
                    replayed_proof,
                    look,
                },
                recall,
                awake,
                hour.for_session(row.refreshed, &recall),
            ),
        };
        match verdict {
            Verdict::Move(change, _) => moved(change),
            Verdict::End(_) => Change::End,
            _ => Change::Keep,
        }
    })?;
    let there = there.ok_or_else(gone)?;
    let grant = match verdict {
        Verdict::Move(_, grant) | Verdict::Again(grant) => grant,
        Verdict::End(why) => {
            hold(&memory.seen).forget(&session);
            return Err(over(why));
        }
        Verdict::Refuse(why) => return Err(over(why)),
        Verdict::Replayed => return Err(no_proof(UseError::Again.to_string())),
        Verdict::Overtaken => {
            return Err(Fault::later("a later refresh came before this one"));
        }
        // With the clock to be trusted, only this is left to wait for.
        Verdict::Later if awake => {
            return Err(Fault::later(
                "the client's keys have not been readable for three days",
            ));
        }
        Verdict::Later => {
            return Err(Fault::later("this server's clock is not right yet"));
        }
    };
    // With the store still in hand, so that whoever comes next with the
    // token this one brought finds it noted that this one was answered.
    hold(&memory.seen).gave(session, there.generation, there.brought, memory.now_ms());
    drop(app);
    tokens(memory, &session, &there, &proof.jkt, grant)
}

/// The change to a session's row that the rules decided on.
fn moved(change: session::Change<'_>) -> Change {
    Change::Move {
        generation: change.generation,
        brought: change.brought,
        jkt: change.jkt.to_owned(),
        refreshed: change.refreshed,
        expires: change.expires,
        key_checked: change.key_checked,
    }
}

/// Whether an assertion that is not signed with the key a session is tied to
/// is signed with one that is in the client's document now. The document is
/// asked for at most once a minute, and only for whoever has the session's
/// own key.
fn by_a_new_key(
    memory: &Memory,
    call: &Call,
    params: &Params,
    client_id: &str,
    proof: &Proof,
) -> bool {
    let mut errand = Errand::signed_in(memory, call.from);
    clients::find(&mut errand, client_id, clients::SURE_MS).is_ok_and(|found| {
        let keys = found.app.keys.as_deref().unwrap_or_default();
        signed(memory, params, client_id, Some(proof), keys).is_ok()
    })
}

/// Reads a client's document again, to see whether the key a session is tied
/// to is still in it: a client that has lost a key takes it out.
fn look_again(memory: &Memory, call: &Call, client_id: &str, keys: &[(String, Key)]) -> Look {
    let mut errand = Errand::signed_in(memory, call.from);
    match clients::find(&mut errand, client_id, clients::SURE_MS) {
        Ok(found) => {
            let listed = found.app.keys.as_deref().unwrap_or_default();
            if keys.iter().all(|key| listed.contains(key)) {
                Look::There
            } else {
                Look::Gone
            }
        }
        Err(_) => Look::Nothing,
    }
}

/// Writes the answer that has the tokens. Every member is there every time:
/// clients keep what one answer left out from the one before.
fn tokens(
    memory: &Memory,
    session: &SessionId,
    there: &OauthSession,
    jkt: &str,
    grant: Grant,
) -> Result<Vec<u8>, Fault> {
    let access = Access {
        session: *session,
        generation: grant.generation,
        issuer: memory.origin.clone(),
        audience: memory.audience.clone(),
        did: there.account.did.clone(),
        jkt: jkt.to_owned(),
        issued: grant.issued,
        expires: grant.expires,
    };
    let access = memory
        .kept
        .access(&access)
        .ok_or_else(|| Fault::ours("an access token could not be written"))?;
    let mut out = b"{\"access_token\":".to_vec();
    json_string(&access, &mut out);
    out.extend_from_slice(b",\"token_type\":\"DPoP\"");
    if grant.refreshes {
        out.extend_from_slice(b",\"refresh_token\":");
        json_string(&memory.kept.refresh(session, grant.generation), &mut out);
    }
    out.extend_from_slice(format!(",\"expires_in\":{},\"scope\":", grant.expires_in()).as_bytes());
    json_string(&there.scope, &mut out);
    out.extend_from_slice(b",\"sub\":");
    json_string(&there.account.did, &mut out);
    out.push(b'}');
    Ok(out)
}

/// Ends the session a token is of, if whoever asks may. An access token
/// that has expired will do, and a refresh token of any generation.
fn revoked(office: Office<'_>, call: &Call, body: &[u8]) -> Result<(), Fault> {
    let memory = office.memory;
    let params = read(office, call, body)?;
    let proof = proof(office, call, "/oauth/revoke")?;
    let token = needed(&params, "token")?;
    let session = memory
        .kept
        .read_refresh(token)
        .map(|(session, _)| session)
        .or_else(|| Some(memory.kept.read_access(token)?.session));
    let Some(session) = session else {
        return Ok(());
    };
    let app = office.app();
    let client_id = params.get("client_id");
    let jkt = proof.as_ref().map(|proof| proof.jkt.as_str());
    let mut ends = false;
    app.store().turn(session.as_bytes(), |there| {
        ends = row(there).may_be_ended_by(client_id, jkt);
        if ends { Change::End } else { Change::Keep }
    })?;
    if ends {
        hold(&memory.seen).forget(&session);
    }
    Ok(())
}

#[cfg(test)]
#[path = "desk_tests.rs"]
mod tests;
