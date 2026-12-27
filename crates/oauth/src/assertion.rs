//! How a client that has a key says who it is (`private_key_jwt`, RFC 7523):
//! a token it signs for each request, checked against the keys its document
//! lists, or against the one its session was begun with.
//!
//! What is checked and what is said when it fails follow the reference,
//! `@atproto/oauth-provider`, with these differences: only ES256 is taken,
//! `jti` must be text, a client's clock may be a little ahead of ours, and
//! ours is allowed to be the one that is wrong. An assertion has no nonce, so
//! only the time of day says that it is fresh.
//!
//! Every fault is `invalid_client`, a second use too, which the reference
//! calls `invalid_grant`: on that a client drops its session, and there is
//! nothing wrong with the session.
//!
//! The same keys sign what an app shows to whoever keeps a space, to say that
//! it is the app that asks: see [`check_attestation`].

use crate::dpop::Proof;
use crate::jwk::{Key, Verify};
use crate::jwt::{Jwt, JwtError};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::Value;

/// The `client_assertion_type` there has to be: that it is a signed token.
pub const ASSERTION_TYPE: &str = "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";

/// The most keys kept of one client's set. A client needs one, and two while
/// it changes from one to another.
const MAX_KEYS: usize = 64;

/// How many seconds an assertion is good for after it was made, which is the
/// least atproto asks for.
const GOOD_FOR: i64 = 60;

/// How many seconds ahead of the time it is a client may say it is. The
/// reference allows none, but two clocks are never quite the same.
const AHEAD: i64 = 30;

/// Reads a key set: the keys in it that a client may sign with, each with its
/// id (`kid`), or `None` if it is not a key set. A key that cannot be used
/// here is passed over: a client may list others for other servers, and may
/// have none left. Whatever else the set is filled with is let go.
pub fn read_keys(set: &Value) -> Option<Vec<(String, Key)>> {
    match set.get("keys") {
        Some(Value::Array(keys)) => Some(keys.iter().filter_map(usable).take(MAX_KEYS).collect()),
        _ => None,
    }
}

/// The key with this id. With two of the same id there is no telling which is
/// meant, so that is as good as none.
fn find<'a>(keys: &'a [(String, Key)], kid: &str) -> Option<&'a Key> {
    let mut found = keys.iter().filter(|(id, _)| id == kid);
    match (found.next(), found.next()) {
        (Some((_, key)), None) => Some(key),
        _ => None,
    }
}

/// A key and its id, if this server can check a signature with it and its
/// owner means it for that.
fn usable(jwk: &Value) -> Option<(String, Key)> {
    let Some(Value::Text(kid)) = jwk.get("kid") else {
        return None;
    };
    // Each of these may be left out, and says one thing if it is there.
    let says = |name: &str, only: &str| match jwk.get(name) {
        None => true,
        Some(Value::Text(text)) => text == only,
        Some(_) => false,
    };
    let to_verify = match jwk.get("key_ops") {
        None => true,
        Some(Value::Array(uses)) => uses
            .iter()
            .any(|one| matches!(one, Value::Text(one) if one == "verify")),
        Some(_) => false,
    };
    if kid.is_empty() || !says("alg", "ES256") || !says("use", "sig") || !to_verify {
        return None;
    }
    Some((kid.clone(), Key::from_jwk(jwk).ok()?))
}

/// What a request says about who sent it.
#[derive(Debug, Clone, Copy)]
pub struct Sender<'a> {
    /// `client_assertion_type`.
    pub kind: &'a str,
    /// `client_assertion`.
    pub assertion: &'a str,
    /// `client_id`.
    pub client_id: &'a str,
    /// The proof that came with the request, if one did, once it was found
    /// good.
    pub proof: Option<&'a Proof>,
}

/// An assertion that was good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assertion {
    /// The id of the key that signed it.
    pub kid: String,
    /// The key.
    pub key: Key,
    /// What the client named this assertion, so that it can be used only
    /// once: see [`Replays`](crate::dpop::Replays). It is never empty, and
    /// can be thousands of characters long.
    pub jti: String,
    /// When the client says it made it, in seconds since 1970.
    pub iat: i64,
}

/// Why a client is not taken to be who it says it is. The last two are found
/// by the caller, who knows what else came and what came before, and are here
/// for their names and their words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssertionError {
    /// `client_assertion_type` is not [`ASSERTION_TYPE`].
    Kind,
    /// The token does not hold up.
    Token(JwtError),
    /// The header does not say which key.
    NoKid,
    /// The client has no key of that id that can be used, or has two. A
    /// newer copy of its keys may have it.
    UnknownKey,
    /// The key is the same as the one that signed the proof (DPoP), so
    /// whoever has the one has the other.
    SharedKey,
    /// The assertion is good but for its times, and the proof that came with
    /// it is fresh and says it is the time the assertion says. So it is this
    /// server's clock that is wrong, and the client should try again later.
    Clock,
    /// A client with a key sent no assertion.
    Absent,
    /// The assertion was used before.
    Reused,
}

impl AssertionError {
    /// The error's name, as clients know it.
    pub fn code(&self) -> &'static str {
        match self {
            AssertionError::Clock => "temporarily_unavailable",
            AssertionError::Absent => "invalid_request",
            _ => "invalid_client",
        }
    }
}

impl fmt::Display for AssertionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AssertionError::Token(why) => {
                return write!(f, "Validation of \"client_assertion\" failed: {why}");
            }
            AssertionError::Kind => "client_assertion_type is missing, or is not one this server takes",
            AssertionError::NoKid => "\"kid\" required in client_assertion",
            AssertionError::UnknownKey => {
                "Validation of \"client_assertion\" failed: no applicable key found in the JSON Web Key Set"
            }
            AssertionError::SharedKey => {
                "The DPoP proof must be signed with a different key than the client assertion"
            }
            AssertionError::Clock => "this server's clock is not right yet",
            AssertionError::Absent => {
                "client authentication method \"private_key_jwt\" required a \"client_assertion\""
            }
            AssertionError::Reused => "private_key_jwt jti reused",
        })
    }
}

impl core::error::Error for AssertionError {}

impl From<JwtError> for AssertionError {
    fn from(e: JwtError) -> AssertionError {
        AssertionError::Token(e)
    }
}

/// Holds an assertion's times against `now`: `iat`, and `nbf` and `exp` if it
/// has them.
fn check_times(jwt: &Jwt, iat: i64, now: i64) -> Result<(), JwtError> {
    let latest = now.saturating_add(AHEAD);
    if jwt.time("nbf")?.is_some_and(|begins| begins > latest) {
        return Err(JwtError::Outside("nbf"));
    }
    if jwt.time("exp")?.is_some_and(|ends| ends <= now) {
        return Err(JwtError::Outside("exp"));
    }
    if iat < now.saturating_sub(GOOD_FOR) {
        return Err(JwtError::Old);
    }
    if iat > latest {
        return Err(JwtError::Early);
    }
    Ok(())
}

/// Checks that the client a request names made the assertion in it for this
/// server, in the last minute. `keys` are the client's own, `issuer` is this
/// server, and `now` is the time of day in seconds since 1970.
///
/// Whether it was used before is for the caller to check.
pub fn check(
    sender: &Sender,
    keys: &[(String, Key)],
    issuer: &str,
    now: i64,
    verify: Verify,
) -> Result<Assertion, AssertionError> {
    if sender.kind != ASSERTION_TYPE {
        return Err(AssertionError::Kind);
    }
    let jwt = Jwt::parse(sender.assertion)?;
    let kid = match jwt.header.get("kid") {
        Some(Value::Text(kid)) if !kid.is_empty() => kid,
        _ => return Err(AssertionError::NoKid),
    };
    let key = find(keys, kid).ok_or(AssertionError::UnknownKey)?;
    jwt.signed_by(key, verify)?;
    for name in ["iss", "sub"] {
        match jwt.claims.get(name) {
            None => return Err(JwtError::Missing(name).into()),
            Some(Value::Text(who)) if who == sender.client_id => {}
            Some(_) => return Err(JwtError::Unexpected(name).into()),
        }
    }
    if !jwt.is_for(issuer) {
        return Err(match jwt.claims.get("aud") {
            None => JwtError::Missing("aud").into(),
            Some(_) => JwtError::Unexpected("aud").into(),
        });
    }
    let jti = match jwt.claims.get("jti") {
        None => return Err(JwtError::Missing("jti").into()),
        Some(Value::Text(jti)) if !jti.is_empty() => jti,
        Some(_) => return Err(JwtError::Unexpected("jti").into()),
    };
    if sender
        .proof
        .is_some_and(|proof| proof.jkt == key.thumbprint())
    {
        return Err(AssertionError::SharedKey);
    }
    // The times come last, so that they are all that is wrong when they are
    // put down to our own clock.
    let iat = jwt.issued_at()?;
    if let Err(why) = check_times(&jwt, iat, now) {
        let by_theirs = sender.proof.map(|proof| check_times(&jwt, iat, proof.iat));
        return Err(match by_theirs {
            Some(Ok(())) => AssertionError::Clock,
            _ => why.into(),
        });
    }
    Ok(Assertion {
        kid: kid.clone(),
        key: key.clone(),
        jti: jti.clone(),
        iat,
    })
}

/// The `typ` of a token by which an app says who it is to whoever keeps a
/// space. It has one so that an assertion made for signing in is never taken
/// for this, nor this for an assertion.
const ATTESTATION: &str = "atproto-client-attestation+jwt";

/// How far two servers' clocks may be apart, in seconds. An attestation can
/// go through a third on its way here.
const APART: i64 = 5;

/// How long an attestation may be good for, in seconds. It has to be
/// remembered for that long so that it is used once, and there is no other end
/// to what a stranger could have remembered here.
const MOST_ATTESTED: i64 = 600;

/// An app's word for who it is, read or found good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attested {
    /// The app's id, which is the address of its document.
    pub client_id: String,
    /// What the app named this attestation, so that it can be used only once.
    /// It is never empty, and can be thousands of characters long.
    pub jti: String,
    /// When it says it made it, in seconds since 1970, if it says so.
    pub iat: Option<i64>,
    /// When it is good no longer. It is taken for [`APART`] seconds more.
    pub exp: i64,
}

/// What an attestation says, with nothing checked but that it is one. Whose
/// it says it is has to be known before that app's keys can be looked up.
pub fn read_attestation(jwt: &str) -> Result<Attested, AssertionError> {
    attested(&Jwt::parse(jwt)?).map_err(AssertionError::Token)
}

/// The same for a token taken apart.
fn attested(jwt: &Jwt<'_>) -> Result<Attested, JwtError> {
    if !matches!(jwt.header.get("typ"), Some(Value::Text(typ)) if typ == ATTESTATION) {
        return Err(JwtError::Type);
    }
    let some_text = |name| match jwt.claims.get(name) {
        None => Err(JwtError::Missing(name)),
        Some(Value::Text(text)) if !text.is_empty() => Ok(text.clone()),
        Some(_) => Err(JwtError::Unexpected(name)),
    };
    let client_id = some_text("iss")?;
    if some_text("sub")? != client_id {
        return Err(JwtError::Unexpected("sub"));
    }
    Ok(Attested {
        client_id,
        jti: some_text("jti")?,
        iat: jwt.time("iat")?,
        exp: jwt.time("exp")?.ok_or(JwtError::Missing("exp"))?,
    })
}

/// Checks an attestation: that the app whose keys these are signed it, for
/// `aud`, and that its time has come and is not over. `now` is the time of day
/// in seconds since 1970.
///
/// The keys are those of the app [`read_attestation`] named, by its document.
/// Whether this one was used before is for the caller to check, and only once
/// this has found it good. What is wrong is always [`AssertionError::Token`]
/// or [`AssertionError::UnknownKey`]. The words of those are about signing in,
/// and the caller has its own.
pub fn check_attestation(
    jwt: &str,
    keys: &[(String, Key)],
    aud: &str,
    now: i64,
    verify: Verify,
) -> Result<Attested, AssertionError> {
    let jwt = Jwt::parse(jwt)?;
    let attested = attested(&jwt)?;
    if !jwt.is_for(aud) {
        return Err(JwtError::Unexpected("aud").into());
    }
    let latest = now.saturating_add(APART);
    for name in ["iat", "nbf"] {
        if jwt.time(name)?.is_some_and(|time| time > latest) {
            return Err(JwtError::Outside(name).into());
        }
    }
    if attested.exp < now.saturating_sub(APART)
        || attested.exp > latest.saturating_add(MOST_ATTESTED)
    {
        return Err(JwtError::Outside("exp").into());
    }
    // An app that has one key need not say which it is.
    let key = match (jwt.header.get("kid"), keys) {
        (None, [(_, only)]) => Some(only),
        (Some(Value::Text(kid)), _) => find(keys, kid),
        _ => None,
    };
    jwt.signed_by(key.ok_or(AssertionError::UnknownKey)?, verify)?;
    Ok(attested)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use solarpds_drisl::from_json;
    use solarpds_repo::token::base64url;

    /// The example key of RFC 9449, with `more` put after its members.
    fn jwk(more: &str) -> String {
        format!(
            r#"{{"kty":"EC","crv":"P-256","x":"l8tFrhx-34tV3hRICRDY9zCkDlpBhF42UQUfWVAWBFs","y":"9VE4jf_Ok_o64zbTTlcuNJajHmt6v9TDVrU0CdvGRDA"{more}}}"#
        )
    }

    #[test]
    fn a_key_is_used_only_for_what_its_owner_says() {
        let ask =
            |more: &str| usable(&from_json(jwk(more).as_bytes()).unwrap()).map(|(kid, _)| kid);
        for more in [
            r#","kid":"a""#,
            r#","kid":"a","alg":"ES256","use":"sig","key_ops":["verify"]"#,
            r#","kid":"a","key_ops":["encrypt","verify"]"#,
            r#","kid":"a","x5c":[],"exp":1,"anything":{}"#,
        ] {
            assert_eq!(ask(more).as_deref(), Some("a"), "{more}");
        }
        for more in [
            "",
            r#","kid":"""#,
            r#","kid":7"#,
            r#","kid":"a","alg":"ES384""#,
            r#","kid":"a","alg":null"#,
            r#","kid":"a","use":"enc""#,
            r#","kid":"a","key_ops":[]"#,
            r#","kid":"a","key_ops":["sign"]"#,
            r#","kid":"a","key_ops":"verify""#,
            r#","kid":"a","d":"AA""#,
        ] {
            assert_eq!(ask(more), None, "{more}");
        }
    }

    /// The keys of a set that lists these.
    fn read(keys: &str) -> Vec<(String, Key)> {
        read_keys(&from_json(format!("{{\"keys\":[{keys}]}}").as_bytes()).unwrap()).unwrap()
    }

    #[test]
    fn an_id_that_two_keys_have_names_neither() {
        let (a, b) = (jwk(r#","kid":"a""#), jwk(r#","kid":"b""#));
        let keys = read(&format!("{a},{b},{a}"));
        assert!(find(&keys, "b").is_some());
        for none in ["a", "c", ""] {
            assert_eq!(find(&keys, none), None, "{none:?}");
        }
    }

    #[test]
    fn no_more_than_64_keys_are_kept() {
        let all: Vec<String> = (0..80).map(|i| jwk(&format!(r#","kid":"{i}""#))).collect();
        let keys = read(&all.join(","));
        assert_eq!(keys.len(), MAX_KEYS);
        assert!(find(&keys, "63").is_some() && find(&keys, "64").is_none());
    }

    #[test]
    fn times_are_held_to_the_second_and_no_number_overflows() {
        let ask = |times: &str, now: i64| {
            let header = base64url(br#"{"alg":"ES256"}"#);
            let token = format!("{header}.{}.AA", base64url(times.as_bytes()));
            let jwt = Jwt::parse(&token).unwrap();
            jwt.issued_at().and_then(|iat| check_times(&jwt, iat, now))
        };
        for (times, want) in [
            (r#"{"iat":940}"#, Ok(())),
            (r#"{"iat":939}"#, Err(JwtError::Old)),
            (r#"{"iat":1030}"#, Ok(())),
            (r#"{"iat":1031}"#, Err(JwtError::Early)),
            (r#"{"iat":1000,"exp":1001}"#, Ok(())),
            (r#"{"iat":1000,"exp":1000}"#, Err(JwtError::Outside("exp"))),
            (r#"{"iat":1000,"nbf":1030}"#, Ok(())),
            (r#"{"iat":1000,"nbf":1031}"#, Err(JwtError::Outside("nbf"))),
            ("{}", Err(JwtError::Missing("iat"))),
            (r#"{"iat":"1000"}"#, Err(JwtError::NotATime("iat"))),
            (r#"{"iat":1000,"exp":null}"#, Err(JwtError::NotATime("exp"))),
            (r#"{"iat":-9223372036854775808}"#, Err(JwtError::Old)),
            (r#"{"iat":9223372036854775807}"#, Err(JwtError::Early)),
        ] {
            assert_eq!(ask(times, 1000), want, "{times}");
        }
        assert_eq!(ask(r#"{"iat":9223372036854775807}"#, i64::MAX), Ok(()));
        assert_eq!(ask(r#"{"iat":-9223372036854775808}"#, i64::MIN), Ok(()));
    }
}
