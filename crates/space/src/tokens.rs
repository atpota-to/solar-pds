//! The two tokens that spaces are signed for with: the delegation token and
//! the credential.
//!
//! - A **delegation token** says that an app acts for an account. The
//!   account's server makes it, and the server of the space's authority takes
//!   it, once.
//! - A **credential** lets whoever holds a key read a space, from every server
//!   that has a repo in it. The authority's server makes it and those take it,
//!   as often as they like while it lasts. The key is in it, and each request
//!   is signed with that key: see [`crate::CredentialUse`].
//!
//! Both are signed with the `#atproto` key of the account that issues them, and
//! are told apart by their type alone, which is why
//! `solarpds_repo::token::verify_service` refuses both. The third token of
//! spaces is an app's attestation, which is signed with the app's own key and
//! is in `solarpds_oauth::assertion`.
//!
//! What can be told from the token alone is checked in [`Token::read`], what
//! needs the time in [`Token::in_time`], and what needs the issuer's key in
//! [`Token::signed_by`]. They go in that order, since a key may have to be
//! fetched. Still to do for whoever takes one is whether it was used before or
//! revoked, and whether its space is the one that was asked for.
//!
//! The JSON in a token is read as records are. So a number that is not whole, a
//! claim given twice and base64url with padding are refused, all of which the
//! reference's reader takes and nothing is known to send. A delegation token's
//! life has an end here, and it may not be from the future. The reference looks
//! at neither, and since each token has to be remembered for as long as it is
//! good, someone could have one remembered for years.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{Value, from_json, json_string};
use solarpds_repo::token::{base64url, from_base64url};
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_syntax::{Did, SpaceRef};

/// How far another server's clock may be off, in seconds.
pub const CLOCK_SKEW_SECS: u64 = 5;
/// How long a delegation token made here is good for, in seconds.
pub const DELEGATION_SECS: u64 = 60;
/// How long a credential made here is good for, in seconds.
pub const CREDENTIAL_SECS: u64 = 600;
/// The longest a delegation token may still have to live when it is brought,
/// in seconds, apart from the clocks.
pub const MAX_DELEGATION_SECS: u64 = 600;
/// The longest a credential may live, in seconds. The proposal says so.
pub const MAX_CREDENTIAL_SECS: u64 = 3600;
/// The longest token read, in bytes. One is about 700. With every name in it as
/// long as names may be, it is under 10,000.
pub const MAX_TOKEN_LEN: usize = 10 * 1024;

/// The key that has to have signed, as a token's header names it.
const KEY_ID: &str = "#atproto";

/// Which of the two a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// An account's word that an app acts for it.
    Delegation,
    /// An authority's leave to read a space.
    Credential,
}

impl Kind {
    /// The `typ` in the header.
    fn typ(self) -> &'static str {
        match self {
            Kind::Delegation => "atproto-space-delegation+jwt",
            Kind::Credential => "atproto-space-credential+jwt",
        }
    }
}

/// Why a token is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenError {
    /// It is longer than [`MAX_TOKEN_LEN`].
    TooLong,
    /// It is not three parts of base64url with JSON in the first two, or
    /// something in it is missing or is not what it has to be.
    Malformed,
    /// It is a token of another kind.
    Kind,
    /// Its algorithm is neither of the two that atproto has.
    Algorithm,
    /// It has no issuer, or for a credential not the space's authority.
    Issuer,
    /// Its issuer is no DID.
    IssuerDid,
    /// What it is about is not a space.
    Subject,
    /// It is not for the server of the space's authority.
    Audience,
    /// It does not name a key that its holder has.
    Confirmation,
    /// The key it names is not on P-256.
    HolderKey,
    /// It lives longer than it may, or ends before it starts.
    Life,
    /// It is from the future.
    Early,
    /// It has ended.
    Expired,
    /// The signature is not the key's.
    BadSignature,
}

impl TokenError {
    /// The reference's name for it, which goes out as the error's.
    pub fn code(self) -> &'static str {
        match self {
            TokenError::TooLong
            | TokenError::Malformed
            | TokenError::IssuerDid
            | TokenError::Life
            | TokenError::Early => "BadJwt",
            TokenError::Kind => "BadJwtType",
            TokenError::Issuer => "BadJwtIss",
            TokenError::Subject => "BadJwtSub",
            TokenError::Audience => "BadJwtAudience",
            TokenError::Confirmation => "BadJwtCnf",
            // The reference says so of the request that such a key signs.
            TokenError::HolderKey => "BadSpaceSignature",
            TokenError::Expired => "JwtExpired",
            TokenError::Algorithm | TokenError::BadSignature => "BadJwtSignature",
        }
    }
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TokenError::TooLong => "The token is too long.",
            TokenError::Malformed => "The token is not well formed.",
            TokenError::Kind => "The token is of another type than the one wanted here.",
            TokenError::Algorithm => "The token's algorithm is neither ES256K nor ES256.",
            TokenError::Issuer => "The token's \"iss\" is not the account that has to issue it.",
            TokenError::IssuerDid => "The token's \"iss\" is not a DID.",
            TokenError::Subject => "The token's \"sub\" is not a space.",
            TokenError::Audience => "The token is not for the host of its space.",
            TokenError::Confirmation => "The token's \"cnf\" does not name a key.",
            TokenError::HolderKey => "The key in the token's \"cnf\" is not on P-256.",
            TokenError::Life => "The token lives for longer than it may.",
            TokenError::Early => "The token is from the future.",
            TokenError::Expired => "The token has expired.",
            TokenError::BadSignature => "The token's signature is not its issuer's.",
        })
    }
}

impl core::error::Error for TokenError {}

/// A token that was read. Nothing it says is so until [`Token::signed_by`] has
/// said yes.
#[derive(Debug, Clone)]
pub struct Token<'t> {
    /// Who issued it: a DID, and for a credential the space's authority.
    pub iss: String,
    /// The space it is about, which is a good reference to one. See
    /// [`Token::space`].
    pub sub: String,
    /// The key its holder signs each request with. A credential always has
    /// one, on P-256, and a delegation token never.
    pub cnf: Option<PublicKey>,
    /// What tells it from every other its issuer made. Never empty.
    pub jti: String,
    /// When it was made, in seconds. A credential always says.
    pub iat: Option<u64>,
    /// When it ends, in seconds.
    pub exp: u64,
    kind: Kind,
    curve: Curve,
    signed: &'t str,
    signature: Vec<u8>,
}

impl<'t> Token<'t> {
    /// Takes a token apart and checks all that it says for itself.
    pub fn read(kind: Kind, jwt: &'t str) -> Result<Token<'t>, TokenError> {
        if jwt.len() > MAX_TOKEN_LEN {
            return Err(TokenError::TooLong);
        }
        let (signed, signature) = jwt.rsplit_once('.').ok_or(TokenError::Malformed)?;
        // A fourth part would leave a dot in the claims, which is no base64url.
        let (header, claims) = signed.split_once('.').ok_or(TokenError::Malformed)?;
        let (header, claims) = (object(header)?, object(claims)?);
        let signature = from_base64url(signature).ok_or(TokenError::Malformed)?;

        if text(&header, "typ") != Some(kind.typ()) {
            return Err(TokenError::Kind);
        }
        let curve = match text(&header, "alg").ok_or(TokenError::Malformed)? {
            "ES256K" => Curve::K256,
            "ES256" => Curve::P256,
            _ => return Err(TokenError::Algorithm),
        };
        // Nothing that `crit` could name is understood here, and a token that
        // has it asks to be refused then.
        if text(&header, "kid") != Some(KEY_ID) || header.get("crit").is_some() {
            return Err(TokenError::Malformed);
        }

        let iss = text(&claims, "iss").filter(|iss| !iss.is_empty());
        let iss = iss.ok_or(TokenError::Issuer)?;
        let iss = Did::new(iss).map_err(|_| TokenError::IssuerDid)?;
        let space = text(&claims, "sub").and_then(|text| SpaceRef::new(text).ok());
        let space = space.ok_or(TokenError::Subject)?;
        let exp = time(&claims, "exp")?.ok_or(TokenError::Malformed)?;
        let iat = time(&claims, "iat")?;
        let mut cnf = None;
        match kind {
            Kind::Delegation => {
                if text(&claims, "aud") != Some(&audience(space)) {
                    return Err(TokenError::Audience);
                }
            }
            Kind::Credential => {
                let kid = claims.get("cnf").and_then(|cnf| text(cnf, "kid"));
                let kid = kid.filter(|kid| Did::new(kid).is_ok());
                let kid = kid.ok_or(TokenError::Confirmation)?;
                let key = PublicKey::from_did_key(kid).ok();
                let key = key.filter(|key| key.curve() == Curve::P256);
                cnf = Some(key.ok_or(TokenError::HolderKey)?);
            }
        }
        let jti = text(&claims, "jti").filter(|jti| !jti.is_empty());
        let jti = jti.ok_or(TokenError::Malformed)?;
        if kind == Kind::Credential {
            let lives = exp.checked_sub(iat.ok_or(TokenError::Malformed)?);
            if !matches!(lives, Some(1..=MAX_CREDENTIAL_SECS)) {
                return Err(TokenError::Life);
            }
            if iss != space.authority() {
                return Err(TokenError::Issuer);
            }
        }
        Ok(Token {
            iss: iss.to_string(),
            sub: space.to_string(),
            cnf,
            jti: jti.to_string(),
            iat,
            exp,
            kind,
            curve,
            signed,
            signature,
        })
    }

    /// The space it is about.
    pub fn space(&self) -> Option<SpaceRef<'_>> {
        SpaceRef::new(&self.sub).ok()
    }

    /// Whether it is good now, give or take [`CLOCK_SKEW_SECS`].
    pub fn in_time(&self, now_secs: u64) -> Result<(), TokenError> {
        let latest = now_secs.saturating_add(CLOCK_SKEW_SECS);
        if self.iat.is_some_and(|iat| iat > latest) {
            return Err(TokenError::Early);
        }
        if now_secs.saturating_sub(CLOCK_SKEW_SECS) >= self.exp {
            return Err(TokenError::Expired);
        }
        // A credential's own life has been held to its limit already.
        if self.kind == Kind::Delegation && self.exp > latest.saturating_add(MAX_DELEGATION_SECS) {
            return Err(TokenError::Life);
        }
        Ok(())
    }

    /// Whether `key`, the issuer's `#atproto` key, signed it. Of the two
    /// signatures that exist for each, only the low-S one is good.
    ///
    /// It is not good either if the algorithm named is that of another curve
    /// than the key's. Someone who has changed from one curve to the other gets
    /// that answer while the old key is still remembered, so it too is a reason
    /// to look the key up afresh.
    pub fn signed_by(&self, key: &PublicKey) -> Result<(), TokenError> {
        if key.curve() != self.curve {
            return Err(TokenError::BadSignature);
        }
        key.verify(self.signed.as_bytes(), &self.signature)
            .map_err(|_| TokenError::BadSignature)
    }
}

/// One of the first two parts of a token: base64url of a JSON object.
fn object(part: &str) -> Result<Value, TokenError> {
    let json = from_base64url(part).ok_or(TokenError::Malformed)?;
    match from_json(&json) {
        Ok(object @ Value::Map(_)) => Ok(object),
        _ => Err(TokenError::Malformed),
    }
}

/// The text called `name` in an object, if it is text.
fn text<'v>(object: &'v Value, name: &str) -> Option<&'v str> {
    match object.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

/// The time called `name`, if there is one. It has to be a whole number of
/// seconds that is not below 0.
fn time(claims: &Value, name: &str) -> Result<Option<u64>, TokenError> {
    match claims.get(name) {
        None => Ok(None),
        Some(Value::Int(secs)) => u64::try_from(*secs)
            .map(Some)
            .map_err(|_| TokenError::Malformed),
        Some(_) => Err(TokenError::Malformed),
    }
}

/// Whom a delegation token for `space` is for: the server that is the
/// authority's, by the name its document has for it.
fn audience(space: SpaceRef<'_>) -> String {
    format!("{}#atproto_pds", space.authority())
}

/// The claims of a delegation token: that an app acts for `iss` in `space`, for
/// [`DELEGATION_SECS`] from `now_secs`. It does not say which app, nor that
/// `iss` may read the space.
///
/// `jti` has to be new and not to be guessed.
pub fn delegation_claims(iss: Did<'_>, space: SpaceRef<'_>, jti: &str, now_secs: u64) -> Vec<u8> {
    let aud = audience(space);
    let start = format!("{{\"iss\":\"{iss}\",\"sub\":\"{space}\",\"aud\":\"{aud}\"");
    finish(start, jti, now_secs, DELEGATION_SECS)
}

/// The claims of a credential for `space`, to be used with `key`, which has to
/// be on P-256, for `lasts` seconds from `now_secs`.
///
/// `jti` has to be new. It is what a credential is revoked by.
pub fn credential_claims(
    space: SpaceRef<'_>,
    key: &PublicKey,
    jti: &str,
    now_secs: u64,
    lasts: u64,
) -> Vec<u8> {
    let (iss, kid) = (space.authority(), key.to_did_key());
    let start = format!("{{\"iss\":\"{iss}\",\"sub\":\"{space}\",\"cnf\":{{\"kid\":\"{kid}\"}}");
    finish(start, jti, now_secs, lasts)
}

/// Puts the claims that both kinds end with after those that `start` has. No
/// DID, space or key has anything in it that JSON would want escaped.
fn finish(start: String, jti: &str, now_secs: u64, lasts: u64) -> Vec<u8> {
    let exp = now_secs.saturating_add(lasts);
    let mut claims = format!("{start},\"iat\":{now_secs},\"exp\":{exp},\"jti\":").into_bytes();
    json_string(jti, &mut claims);
    claims.push(b'}');
    claims
}

/// Makes a token of claims, signed with the issuer's `#atproto` key.
pub fn sign_token(kind: Kind, claims: &[u8], key: &SigningKey) -> String {
    let alg = match key.curve() {
        Curve::K256 => "ES256K",
        Curve::P256 => "ES256",
    };
    let typ = kind.typ();
    let header = format!("{{\"alg\":\"{alg}\",\"typ\":\"{typ}\",\"kid\":\"{KEY_ID}\"}}");
    let mut token = base64url(header.as_bytes());
    token.push('.');
    token.push_str(&base64url(claims));
    let signature = key.sign(token.as_bytes());
    token.push('.');
    token.push_str(&base64url(&signature));
    token
}
