//! Signed tokens, taken apart: the form that DPoP proofs and client
//! assertions come in.
//!
//! A token is three parts of base64url with dots between them: a header and
//! claims, both JSON objects, and a signature over those two as they were
//! written. The tokens read here are signed by clients, always with ES256.
//! The ones this server signs for itself are in `solarpds_repo::token`.
//!
//! The JSON is read as records are, which is stricter than the reference,
//! whose reader is JavaScript's: it takes no number that is not whole or
//! does not fit in 64 bits, no key given twice, and nothing nested more than
//! 32 deep. Base64url with padding is refused as well. No client library for
//! atproto that was looked at writes any of these, but `iat` with a fraction
//! is allowed by RFC 7519 and easy to write by hand, so it has an error of
//! its own.

use crate::jwk::{Key, Verify};
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{JsonErrorKind, Value, from_json};
use solarpds_repo::token::from_base64url;

/// The longest token taken apart, in bytes. A proof is about 600.
pub const MAX_LEN: usize = 8 * 1024;

/// What is wrong with a token. Where the reference says the same of it, this
/// says it in the same words, since a client's developer may look them up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JwtError {
    /// It is longer than [`MAX_LEN`].
    TooLong,
    /// It is not three parts with dots between them.
    Parts,
    /// Its header is not base64url of a JSON object.
    Header,
    /// Its claims are not base64url of a JSON object.
    Claims,
    /// A number in it is not whole, or does not fit in 64 bits.
    Number,
    /// Its header says that something in it must be understood, and nothing
    /// that may be named there is.
    Critical,
    /// It is not signed with ES256.
    Algorithm,
    /// The signature is not the key's.
    Signature,
    /// It is a token of another type.
    Type,
    /// This claim is missing.
    Missing(&'static str),
    /// This claim says something other than it has to.
    Unexpected(&'static str),
    /// This claim should be a time, and is not a number.
    NotATime(&'static str),
    /// The time in this claim, `nbf` or `exp`, says not now.
    Outside(&'static str),
    /// It was made too long ago.
    Old,
    /// It was made in the future.
    Early,
}

impl fmt::Display for JwtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match *self {
            JwtError::TooLong => "the token is too long",
            JwtError::Parts => "Invalid Compact JWS",
            JwtError::Header => "JWS Protected Header is invalid",
            JwtError::Claims => "JWT Claims Set must be a top-level JSON object",
            JwtError::Number => "every number must be whole and fit in 64 bits",
            JwtError::Critical => "no \"crit\" extension is supported",
            JwtError::Algorithm => "the algorithm must be ES256",
            JwtError::Signature => "signature verification failed",
            JwtError::Type => "unexpected \"typ\" JWT header value",
            JwtError::Missing(claim) => return write!(f, "missing required \"{claim}\" claim"),
            JwtError::Unexpected(claim) => return write!(f, "unexpected \"{claim}\" claim value"),
            JwtError::NotATime(claim) => return write!(f, "\"{claim}\" claim must be a number"),
            JwtError::Outside(claim) => {
                return write!(f, "\"{claim}\" claim timestamp check failed");
            }
            JwtError::Old => "\"iat\" claim timestamp check failed (too far in the past)",
            JwtError::Early => "\"iat\" claim timestamp check failed (it should be in the past)",
        };
        f.write_str(why)
    }
}

impl core::error::Error for JwtError {}

/// A token taken apart. Nothing in it is to be believed before
/// [`Jwt::signed_by`] has said whose it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jwt<'a> {
    /// The header, a map.
    pub header: Value,
    /// The claims, a map.
    pub claims: Value,
    /// What the signature is over: the first two parts and the dot between.
    pub signed: &'a str,
    /// The signature's bytes, however many came.
    pub signature: Vec<u8>,
}

/// The object that one part of a token holds. `otherwise` says which part it
/// is, if it holds none.
fn object(part: &str, otherwise: JwtError) -> Result<Value, JwtError> {
    let json = from_base64url(part).ok_or(otherwise)?;
    match from_json(&json) {
        Ok(object @ Value::Map(_)) => Ok(object),
        Err(e) if e.kind == JsonErrorKind::NotAnInteger => Err(JwtError::Number),
        _ => Err(otherwise),
    }
}

impl<'a> Jwt<'a> {
    /// Takes a token apart, checking its form and that it says it is signed
    /// with ES256.
    pub fn parse(token: &'a str) -> Result<Jwt<'a>, JwtError> {
        if token.len() > MAX_LEN {
            return Err(JwtError::TooLong);
        }
        let (signed, signature) = token.rsplit_once('.').ok_or(JwtError::Parts)?;
        let (header, claims) = signed.split_once('.').ok_or(JwtError::Parts)?;
        if claims.contains('.') {
            return Err(JwtError::Parts);
        }
        let header = object(header, JwtError::Header)?;
        // `crit` lists what a reader must understand or refuse the token.
        // Nothing that may be listed is of use here, so any list is refused.
        if header.get("crit").is_some() {
            return Err(JwtError::Critical);
        }
        if !matches!(header.get("alg"), Some(Value::Text(alg)) if alg == "ES256") {
            return Err(JwtError::Algorithm);
        }
        Ok(Jwt {
            header,
            claims: object(claims, JwtError::Claims)?,
            signed,
            signature: from_base64url(signature).ok_or(JwtError::Signature)?,
        })
    }

    /// Checks that `key` signed the token. This costs more than all else
    /// that is done with one, so it is best done last.
    pub fn signed_by(&self, key: &Key, verify: Verify) -> Result<(), JwtError> {
        if key.verify(self.signed.as_bytes(), &self.signature, verify) {
            Ok(())
        } else {
            Err(JwtError::Signature)
        }
    }

    /// A claim that is text.
    pub fn text(&self, claim: &str) -> Option<&str> {
        match self.claims.get(claim) {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// Whether the token is for `whom`, by its `aud`, which can name several.
    pub(crate) fn is_for(&self, whom: &str) -> bool {
        let named = |aud: &Value| matches!(aud, Value::Text(aud) if aud == whom);
        match self.claims.get("aud") {
            Some(Value::Array(all)) => all.iter().any(named),
            Some(one) => named(one),
            None => false,
        }
    }

    /// A claim that is a time, in seconds since 1970, if it is there.
    pub fn time(&self, claim: &'static str) -> Result<Option<i64>, JwtError> {
        match self.claims.get(claim) {
            None => Ok(None),
            Some(Value::Int(time)) => Ok(Some(*time)),
            Some(_) => Err(JwtError::NotATime(claim)),
        }
    }

    /// When the token says it was made, which it has to say.
    pub fn issued_at(&self) -> Result<i64, JwtError> {
        self.time("iat")?.ok_or(JwtError::Missing("iat"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use alloc::string::{String, ToString};
    use solarpds_repo::token::base64url;

    /// The least there can be in a header.
    const HEADER: &str = r#"{"alg":"ES256"}"#;

    /// A token whose signature is four bytes of nothing.
    fn token(header: &str, claims: &str) -> String {
        let (header, claims) = (base64url(header.as_bytes()), base64url(claims.as_bytes()));
        format!("{header}.{claims}.AAAAAA")
    }

    #[test]
    fn a_token_comes_apart_into_what_was_put_in() {
        let text = token(HEADER, r#"{"a":"b","n":1.0}"#);
        let jwt = Jwt::parse(&text).unwrap();
        assert_eq!(format!("{}.AAAAAA", jwt.signed), text);
        assert_eq!(jwt.signature, [0; 4]);
        assert_eq!(jwt.header.get("alg"), Some(&Value::Text("ES256".into())));
        assert_eq!(
            (jwt.text("a"), jwt.text("n"), jwt.text("c")),
            (Some("b"), None, None)
        );
        assert_eq!(jwt.claims.get("n"), Some(&Value::Int(1)));
    }

    #[test]
    fn a_token_is_three_parts_of_strict_base64url() {
        // The header is HEADER, `e30` is `{}`, and `e31` is the same with a
        // bit over that says nothing.
        for (text, want) in [
            ("eyJhbGciOiJFUzI1NiJ9.e30.AA", None),
            ("eyJhbGciOiJFUzI1NiJ9.e30.", None),
            ("", Some(JwtError::Parts)),
            ("e30", Some(JwtError::Parts)),
            ("eyJhbGciOiJFUzI1NiJ9.e30", Some(JwtError::Parts)),
            ("eyJhbGciOiJFUzI1NiJ9.e30.AA.", Some(JwtError::Parts)),
            (".eyJhbGciOiJFUzI1NiJ9.e30.AA", Some(JwtError::Parts)),
            ("eyJhbGciOiJFUzI1NiJ9..e30.AA", Some(JwtError::Parts)),
            ("..", Some(JwtError::Header)),
            (".e30.AA", Some(JwtError::Header)),
            ("e30=.e30.AA", Some(JwtError::Header)),
            ("e31.e30.AA", Some(JwtError::Header)),
            (" eyJhbGciOiJFUzI1NiJ9.e30.AA", Some(JwtError::Header)),
            ("eyJhbGciOiJFUzI1NiJ9..AA", Some(JwtError::Claims)),
            ("eyJhbGciOiJFUzI1NiJ9.e+0.AA", Some(JwtError::Claims)),
            ("eyJhbGciOiJFUzI1NiJ9.e30.AA==", Some(JwtError::Signature)),
            ("eyJhbGciOiJFUzI1NiJ9.e30.AB", Some(JwtError::Signature)),
            ("eyJhbGciOiJFUzI1NiJ9.e30.A", Some(JwtError::Signature)),
        ] {
            assert_eq!(Jwt::parse(text).err(), want, "{text:?}");
        }
    }

    #[test]
    fn the_header_and_the_claims_are_json_objects_that_records_could_hold() {
        for (bad, why) in [
            ("[]", None),
            ("null", None),
            ("{", None),
            ("{} {}", None),
            ("", None),
            (r#"{"a":1,"a":1}"#, None),
            (r#"{"$bytes":"AAAA"}"#, None),
            ("{\"a\":\"\\ud800\"}", None),
            (r#"{"a":1.5}"#, Some(JwtError::Number)),
            (r#"{"a":9223372036854775808}"#, Some(JwtError::Number)),
        ] {
            let (header, claims) = (token(bad, "{}"), token(HEADER, bad));
            assert_eq!(
                Jwt::parse(&header),
                Err(why.unwrap_or(JwtError::Header)),
                "{bad}"
            );
            assert_eq!(
                Jwt::parse(&claims),
                Err(why.unwrap_or(JwtError::Claims)),
                "{bad}"
            );
        }
        let nested = |deep: usize| format!("{}{{}}{}", "{\"a\":".repeat(deep), "}".repeat(deep));
        assert!(Jwt::parse(&token(HEADER, &nested(31))).is_ok());
        assert_eq!(
            Jwt::parse(&token(HEADER, &nested(32))),
            Err(JwtError::Claims)
        );
    }

    #[test]
    fn a_header_that_asks_for_anything_to_be_understood_is_refused() {
        for crit in [r#"["exp"]"#, r#"["b64"]"#, "[]", "null"] {
            let text = token(&format!(r#"{{"alg":"ES256","crit":{crit}}}"#), "{}");
            assert_eq!(Jwt::parse(&text), Err(JwtError::Critical), "{crit}");
        }
        // Among the claims it is a name like any other.
        assert!(Jwt::parse(&token(HEADER, r#"{"crit":["exp"]}"#)).is_ok());
    }

    #[test]
    fn a_token_signed_with_anything_but_es256_is_refused() {
        for header in [
            "{}",
            r#"{"alg":"none"}"#,
            r#"{"alg":"HS256"}"#,
            r#"{"alg":"es256"}"#,
            r#"{"alg":"ES256K"}"#,
            r#"{"alg":["ES256"]}"#,
            r#"{"alg":null}"#,
        ] {
            let text = token(header, "{}");
            assert_eq!(Jwt::parse(&text), Err(JwtError::Algorithm), "{header}");
        }
    }

    #[test]
    fn a_token_over_8_kib_is_not_looked_at() {
        let long = |n: usize| "A".repeat(n);
        assert_eq!(Jwt::parse(&long(MAX_LEN)), Err(JwtError::Parts));
        assert_eq!(Jwt::parse(&long(MAX_LEN + 1)), Err(JwtError::TooLong));
    }

    #[test]
    fn errors_name_the_claim() {
        for (error, words) in [
            (JwtError::Missing("iss"), "missing required \"iss\" claim"),
            (
                JwtError::Unexpected("aud"),
                "unexpected \"aud\" claim value",
            ),
            (JwtError::NotATime("iat"), "\"iat\" claim must be a number"),
            (
                JwtError::Outside("exp"),
                "\"exp\" claim timestamp check failed",
            ),
        ] {
            assert_eq!(error.to_string(), words);
        }
    }
}
