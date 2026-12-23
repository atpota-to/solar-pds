//! Asking the servers of those who write in the spaces here where their repos
//! are, after a start or a sleep.
//!
//! Each of them tells this server when it writes, and gives up on one that it
//! cannot reach, some after a day. What was said while this server slept may
//! never be said again until that writer writes once more. So each is asked,
//! one after the other, and an answer that is newer than what is known is taken
//! as their word for it. Whoever is not there, or says something that nothing
//! can be made of just yet, is asked again: see [`super::whom`]. Any other
//! answer is the last.
//!
//! The question is the one that somebody asks who keeps a copy of the space.
//! It takes a credential, which the space's authority makes for itself. The
//! answer's MAC is not checked: it comes over TLS from the server that the
//! writer's own document names, as a notice of theirs would.

use super::desk::End;
use super::sending::{PATIENCE, WHOLE, claim, is_there};
use crate::oauth::{Ask, Errand, Missing, Told, random};
use crate::respond::procedure::new_token_id;
use crate::space::identities::{forget_failure, identity, origin};
use crate::space::managed::in_query;
use crate::space::notify::{Refused, Word, accept};
use crate::space::{Office, may_pass};
use solarpds_drisl::{Value, from_json};
use solarpds_repo::token::base64url;
use solarpds_repo::{Curve, SigningKey};
use solarpds_space::{Kind, credential_claims};
use solarpds_store::space::FarWriter;
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::time::Instant;

/// The method they are asked with.
const LATEST_COMMIT: &str = "com.atproto.space.getLatestCommit";

/// How long the credential lasts that they are asked with, in seconds. It is
/// for one question.
const LASTS_SECS: u64 = 60;

/// Asks the server of one of them, and takes what it says.
pub(super) fn ask(office: Office<'_>, job: u64, writer: &FarWriter) -> End {
    let (Ok(space), Ok(did)) = (SpaceRef::new(&writer.space), Did::new(&writer.did)) else {
        return End::Nothing;
    };
    let mut errand = Errand::own(office.memory, Instant::now() + WHOLE);
    let Ok(who) = identity(office, &mut errand, did, false) else {
        // They may be here themselves in a moment.
        forget_failure(office.memory, did);
        return End::Nowhere;
    };
    let Some(at) = who.pds() else {
        return End::Nowhere;
    };
    if Some(&at) == origin(&office.memory.origin).as_ref() {
        // They are here, and not active. There is nobody to ask.
        return End::Nothing;
    }
    if let Some(end) = claim(office, job, &at) {
        return end;
    }
    let key = random::<32>().ok();
    let key = key.and_then(|bytes| SigningKey::from_bytes(Curve::P256, &bytes).ok());
    let Some(key) = key else {
        return End::Ours;
    };
    let Some(credential) = credential(office, space, &key) else {
        return End::Nothing;
    };
    let told = match asked(&mut errand, &at, &key, &credential, (space, did)) {
        Ok(told) => told,
        Err(Missing::Theirs(_)) => return End::Failed(None),
        Err(Missing::NoTurn(_)) => return End::Ours,
    };
    if may_pass(told.status) {
        // What it cannot say of this repo it may say of the next, unless it
        // has been asked too much already.
        return if is_there(&told) && told.status != 429 {
            End::NotNow(told.retry_after)
        } else {
            End::Failed(told.retry_after)
        };
    }
    // The credential is no good to it, as when the clock here is not right yet.
    if told.status == 401 {
        return End::NotNow(told.retry_after);
    }
    let word = (told.status == 200)
        .then(|| read(&told.body, space, did))
        .flatten();
    let Some((rev, data)) = word.filter(|(rev, _)| Some(*rev) > writer.repo_rev) else {
        return End::Answered;
    };
    let word = Word {
        space,
        repo: did,
        rev,
        data,
    };
    match accept(office, &mut errand, &word, None) {
        // It cannot be taken now, and nobody will say it again. One that seems
        // to be from hours ahead is not once the clock here is right.
        Err(Refused::App(_) | Refused::Here(_) | Refused::Future) => End::NotNow(None),
        Ok(_) | Err(Refused::No) => End::Answered,
    }
}

/// A credential for a space, made out to `key` by the space's authority. None
/// if that is not active here any more, or has no such space.
fn credential(office: Office<'_>, space: SpaceRef<'_>, key: &SigningKey) -> Option<String> {
    let now = office.memory.spaces.now_secs();
    let jti = new_token_id().ok()?;
    let claims = credential_claims(space, &key.public(), &jti, now, LASTS_SECS);
    let app = office.app();
    let store = app.store();
    let hosted = store.hosted_space(space).ok()??;
    hosted.policy()?;
    if !store.power().ok()?.state.writes_open() {
        return None;
    }
    let active = store.account_status(&hosted.account).ok()?.is_none();
    active
        .then(|| store.space_sign(&hosted.account, Kind::Credential, &claims))?
        .ok()?
}

/// Asks. The request is signed with the key that the credential is made out
/// to, which says that whoever sends it is who was given it.
fn asked(
    errand: &mut Errand<'_>,
    at: &str,
    key: &SigningKey,
    credential: &str,
    (space, repo): (SpaceRef<'_>, Did<'_>),
) -> Result<Told, Missing> {
    let url = format!(
        "{at}/xrpc/{LATEST_COMMIT}?space={}&repo={}",
        in_query(space.as_str()),
        in_query(repo.as_str())
    );
    let authorization = format!("Atproto-Space-Credential {credential}");
    let shown = shown(key, &authorization, repo.as_str());
    let headers = shown
        .each_ref()
        .map(|(name, value)| (*name, value.as_str()));
    let ask = Ask {
        method: "GET",
        url: &url,
        authorization: Some(&authorization),
        headers: &headers,
        json: b"",
    };
    errand.ask(&ask, PATIENCE)
}

/// The headers that go with a credential made out to `key` and shown to
/// `audience`, and that ask for a MAC, without which a server need not
/// answer.
fn shown(key: &SigningKey, authorization: &str, audience: &str) -> [(&'static str, String); 4] {
    const TAG: &str = "atproto-space-credential";
    const COMMIT: &str = "atproto-space-commit";
    let covered = format!("(\"authorization\" \"atproto-space-audience\");tag=\"{TAG}\"");
    let base = format!(
        "\"authorization\": {authorization}\n\"atproto-space-audience\": {audience}\n\
         \"@signature-params\": {covered}"
    );
    let signature = base64(&key.sign(base.as_bytes()));
    let public = key.public().to_did_key();
    [
        ("atproto-space-audience", audience.to_owned()),
        ("signature-input", format!("sig={covered}")),
        ("signature", format!("sig=:{signature}:")),
        (
            "accept-signature",
            format!("mac=(\"{COMMIT}\";sf);keyid=\"{public}\";tag=\"{COMMIT}\""),
        ),
    ]
}

/// Bytes in standard base64 with its padding, as a header has them.
fn base64(bytes: &[u8]) -> String {
    let mut text = base64url(bytes).replace('-', "+").replace('_', "/");
    while !text.len().is_multiple_of(4) {
        text.push('=');
    }
    text
}

/// The revision and the digest of the commit in an answer, if it is about this
/// repo.
fn read(body: &[u8], space: SpaceRef<'_>, repo: Did<'_>) -> Option<(Tid, [u8; 32])> {
    let answer = from_json(body).ok()?;
    let commit = answer.get("commit")?;
    let says = |name| match commit.get(name) {
        Some(Value::Text(text)) => Some(text.as_str()),
        _ => None,
    };
    if (says("space"), says("repo")) != (Some(space.as_str()), Some(repo.as_str())) {
        return None;
    }
    let Some(Value::Bytes(data)) = commit.get("data") else {
        return None;
    };
    Some((
        Tid::parse(says("rev")?).ok()?,
        data.as_slice().try_into().ok()?,
    ))
}

#[cfg(test)]
#[path = "asking_tests.rs"]
mod tests;
