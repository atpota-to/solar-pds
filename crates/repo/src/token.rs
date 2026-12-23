//! Session tokens: JSON Web Tokens signed with HMAC-SHA256 under a secret
//! only the server knows, as the reference implementation gives out. What
//! the claims mean is for the caller; this signs, checks and takes apart.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use hmac::{Hmac, Mac};
use sha2::Sha256;

const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64url with no padding, as JWTs use it.
pub fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..=chunk.len() {
            let index = ((n >> (18 - 6 * i)) & 63) as usize;
            out.push(char::from(BASE64URL.get(index).copied().unwrap_or(b'A')));
        }
    }
    out
}

/// The bytes of base64url with no padding, or `None` if it is not that.
pub fn from_base64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut have = 0;
    for byte in text.bytes() {
        let value = u32::from(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        });
        acc = (acc << 6) | value;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((acc >> have) as u8);
        }
    }
    // Left-over bits must be zero, and a single character is never whole.
    if have >= 6 || acc & ((1 << have) - 1) != 0 {
        return None;
    }
    Some(out)
}

/// Why a token was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenError {
    /// It is not three parts of base64url, or its header is not one this
    /// signs.
    Malformed,
    /// The signature is not this secret's, or this key's.
    BadSignature,
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TokenError::Malformed => "the token is malformed",
            TokenError::BadSignature => "the token's signature does not check",
        })
    }
}

impl core::error::Error for TokenError {}

/// HMAC-SHA256 over `signed`. HMAC takes a key of any length, so this is
/// never `None` in fact.
fn mac(secret: &[u8], signed: &[u8]) -> Option<Hmac<Sha256>> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret).ok()?;
    mac.update(signed);
    Some(mac)
}

/// A token of type `typ` with these claims, given as a JSON object, signed
/// with `secret`. `None` only if HMAC refused the key, which it does not.
pub fn sign(typ: &str, claims_json: &[u8], secret: &[u8]) -> Option<String> {
    let mut header = String::from("{\"alg\":\"HS256\",\"typ\":\"");
    header.push_str(typ);
    header.push_str("\"}");
    let mut token = base64url(header.as_bytes());
    token.push('.');
    token.push_str(&base64url(claims_json));
    let signature = mac(secret, token.as_bytes())?.finalize().into_bytes();
    token.push('.');
    token.push_str(&base64url(&signature));
    Some(token)
}

/// Checks a token's signature against `secret`, and returns its type and
/// its claims, as the JSON object they were signed as. Only HS256 is taken.
pub fn verify(token: &str, secret: &[u8]) -> Result<(String, Vec<u8>), TokenError> {
    let mut parts = token.split('.');
    let (Some(header), Some(claims), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(TokenError::Malformed);
    };
    let signed_len = header.len() + 1 + claims.len();
    let signed = token.get(..signed_len).ok_or(TokenError::Malformed)?;
    let signature = from_base64url(signature).ok_or(TokenError::Malformed)?;
    mac(secret, signed.as_bytes())
        .ok_or(TokenError::BadSignature)?
        .verify_slice(&signature)
        .map_err(|_| TokenError::BadSignature)?;
    let header = from_base64url(header).ok_or(TokenError::Malformed)?;
    let header = solarpds_drisl::from_json(&header).map_err(|_| TokenError::Malformed)?;
    use solarpds_drisl::Value;
    if header.get("alg") != Some(&Value::Text("HS256".into())) {
        return Err(TokenError::Malformed);
    }
    let typ = match header.get("typ") {
        Some(Value::Text(typ)) => typ.clone(),
        _ => return Err(TokenError::Malformed),
    };
    let claims = from_base64url(claims).ok_or(TokenError::Malformed)?;
    Ok((typ, claims))
}

/// A service token: claims, given as a JSON object, signed with an
/// account's own key, as the reference's `createServiceJwt` makes them. The
/// service it is for checks it against the account's DID document.
pub fn sign_service(claims_json: &[u8], key: &crate::SigningKey) -> String {
    let alg = match key.curve() {
        crate::Curve::K256 => "ES256K",
        crate::Curve::P256 => "ES256",
    };
    let mut token = base64url(alloc::format!("{{\"typ\":\"JWT\",\"alg\":\"{alg}\"}}").as_bytes());
    token.push('.');
    token.push_str(&base64url(claims_json));
    let signature = key.sign(token.as_bytes());
    token.push('.');
    token.push_str(&base64url(&signature));
    token
}

/// The claims of a token, as the JSON object they were signed as, taken out
/// without checking anything: only to see which kind of token it is.
pub fn claims_unchecked(token: &str) -> Option<Vec<u8>> {
    let mut parts = token.split('.');
    let (Some(_), Some(claims), Some(_), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    from_base64url(claims)
}

/// Checks a service token's signature against an account's key, as a
/// service checks one, and returns its claims, as the JSON object they were
/// signed as. The algorithm named must be the key's: ES256K for secp256k1,
/// ES256 for P-256. A token typed as a session's access or refresh token,
/// as a DPoP proof, or as one of the three tokens of spaces is refused, as
/// the reference refuses them. What the claims say is for the caller to
/// check.
///
/// The signature must be the low-S one. The reference also takes the other,
/// but every token an account signs is made by its server, and this one
/// makes only low-S signatures.
pub fn verify_service(token: &str, key: &crate::PublicKey) -> Result<Vec<u8>, TokenError> {
    service_claims(token, key, crate::PublicKey::verify)
}

/// The same for a token another server made, whose signature may be the
/// high-S one.
pub fn verify_service_either(token: &str, key: &crate::PublicKey) -> Result<Vec<u8>, TokenError> {
    service_claims(token, key, crate::PublicKey::verify_either)
}

/// One of [`crate::PublicKey`]'s two ways to check a signature.
type Check = fn(&crate::PublicKey, &[u8], &[u8]) -> Result<(), crate::BadSignature>;

fn service_claims(
    token: &str,
    key: &crate::PublicKey,
    check: Check,
) -> Result<Vec<u8>, TokenError> {
    let mut parts = token.split('.');
    let (Some(header), Some(claims), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(TokenError::Malformed);
    };
    let header_bytes = from_base64url(header).ok_or(TokenError::Malformed)?;
    let header_value =
        solarpds_drisl::from_json(&header_bytes).map_err(|_| TokenError::Malformed)?;
    use solarpds_drisl::Value;
    let want = match key.curve() {
        crate::Curve::K256 => "ES256K",
        crate::Curve::P256 => "ES256",
    };
    if header_value.get("alg") != Some(&Value::Text(want.into())) {
        return Err(TokenError::Malformed);
    }
    if let Some(typ) = header_value.get("typ") {
        let Value::Text(typ) = typ else {
            return Err(TokenError::Malformed);
        };
        if [
            "at+jwt",
            "refresh+jwt",
            "dpop+jwt",
            "atproto-space-delegation+jwt",
            "atproto-space-credential+jwt",
            "atproto-client-attestation+jwt",
        ]
        .contains(&typ.as_str())
        {
            return Err(TokenError::Malformed);
        }
    }
    let signed_len = header.len() + 1 + claims.len();
    let signed = token.get(..signed_len).ok_or(TokenError::Malformed)?;
    let signature = from_base64url(signature).ok_or(TokenError::Malformed)?;
    check(key, signed.as_bytes(), &signature).map_err(|_| TokenError::BadSignature)?;
    from_base64url(claims).ok_or(TokenError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_both_ways() {
        // RFC 4648's vectors, in the URL alphabet with no padding.
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg"),
            ("fo", "Zm8"),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg"),
            ("fooba", "Zm9vYmE"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64url(plain.as_bytes()), coded);
            assert_eq!(from_base64url(coded).as_deref(), Some(plain.as_bytes()));
        }
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        for bad in ["Z", "Zh", "Zm9vY", "Zm+v", "Zm9v=", "Zm9 v"] {
            assert_eq!(from_base64url(bad), None, "{bad}");
        }
    }

    #[test]
    fn signed_and_checked() {
        let token = sign("at+jwt", br#"{"sub":"did:plc:x"}"#, b"secret").unwrap_or_default();
        let (typ, claims) = verify(&token, b"secret").unwrap_or_default();
        assert_eq!(
            (typ.as_str(), claims.as_slice()),
            ("at+jwt", &br#"{"sub":"did:plc:x"}"#[..])
        );
        assert_eq!(verify(&token, b"other"), Err(TokenError::BadSignature));
        let mut tampered = token.clone();
        tampered.insert(token.find('.').unwrap_or(0) + 2, 'A');
        assert!(verify(&tampered, b"secret").is_err());
        assert_eq!(verify("a.b", b"secret"), Err(TokenError::Malformed));
        assert_eq!(verify("a.b.c.d", b"secret"), Err(TokenError::Malformed));
        // Another algorithm, even with a good signature over it, is refused.
        let header = base64url(br#"{"alg":"none","typ":"at+jwt"}"#);
        let claims = base64url(b"{}");
        let body = alloc::format!("{header}.{claims}");
        let signature = mac(b"secret", body.as_bytes())
            .map(|m| base64url(&m.finalize().into_bytes()))
            .unwrap_or_default();
        assert_eq!(
            verify(&alloc::format!("{body}.{signature}"), b"secret"),
            Err(TokenError::Malformed)
        );
    }
}
