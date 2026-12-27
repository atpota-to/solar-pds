//! Public keys as JSON Web Keys, and the thumbprint a key is known by.
//!
//! Only P-256 keys, for ES256: the one algorithm atproto requires every
//! client and server to have, and the only one this server says it takes.
//!
//! Whether a key made a signature is not worked out here. It costs more than
//! all else that is done with a token, and a server has a quick way to do it
//! that needs an operating system, so the caller gives one: a [`Verify`].

use alloc::string::String;
use core::fmt;
use p256::ecdsa::VerifyingKey;
use solarpds_drisl::{Value, sha256};
use solarpds_repo::token::{base64url, from_base64url};

/// Why a JSON Web Key was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JwkError {
    /// It is not an elliptic curve key on P-256.
    Kind,
    /// It holds a private key, which whoever sent it should not have sent.
    Private,
    /// A coordinate is missing, is not 32 bytes of base64url, or the two
    /// are not a point on the curve.
    Point,
}

impl fmt::Display for JwkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            JwkError::Kind => "the key is not a P-256 key",
            JwkError::Private => "the key is a private key",
            JwkError::Point => "the key is not a point on P-256",
        })
    }
}

impl core::error::Error for JwkError {}

/// Says whether a key made an ES256 signature over a message. The point is
/// uncompressed (4, then x and y) and is on the curve. The signature is its
/// two numbers, R and S, one after the other.
///
/// Every signature has a twin that is as good, with the other of two values
/// for S. Browsers make either, so both must be taken. The check for commits
/// and service tokens takes one only, and will not do.
pub type Verify = fn(point: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool;

/// A P-256 public key that came as a JSON Web Key: its point, uncompressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key([u8; 65]);

impl Key {
    /// Reads a key. Members that say nothing about the key itself, such as
    /// `kid`, `use` and `alg`, are for the caller.
    pub fn from_jwk(jwk: &Value) -> Result<Key, JwkError> {
        let text = |name: &str| match jwk.get(name) {
            Some(Value::Text(text)) => Some(text.as_str()),
            _ => None,
        };
        if text("kty") != Some("EC") || text("crv") != Some("P-256") {
            return Err(JwkError::Kind);
        }
        if jwk.get("d").is_some() {
            return Err(JwkError::Private);
        }
        match (text("x"), text("y")) {
            (Some(x), Some(y)) => Key::from_coordinates(x, y),
            _ => Err(JwkError::Point),
        }
    }

    /// The key whose coordinates these are, each 32 bytes in base64url.
    pub fn from_coordinates(x: &str, y: &str) -> Result<Key, JwkError> {
        let mut point = [4u8; 65];
        for (from, to) in [(x, 1..33), (y, 33..65)] {
            let bytes = from_base64url(from).ok_or(JwkError::Point)?;
            let slot = point.get_mut(to).ok_or(JwkError::Point)?;
            if bytes.len() != slot.len() {
                return Err(JwkError::Point);
            }
            slot.copy_from_slice(&bytes);
        }
        // This works out only whether the point is on the curve.
        match VerifyingKey::from_sec1_bytes(&point) {
            Ok(_) => Ok(Key(point)),
            Err(_) => Err(JwkError::Point),
        }
    }

    /// The key's x and y, each in base64url: what to keep of a key, for
    /// [`Key::from_coordinates`] to make it again.
    pub fn coordinates(&self) -> (String, String) {
        let [_, both @ ..] = &self.0;
        let (x, y) = both.split_at(32);
        (base64url(x), base64url(y))
    }

    /// The key's thumbprint, as RFC 7638 works it out: the SHA-256 of the
    /// members that make the key, in base64url. Each coordinate has one
    /// spelling only, so a key has one thumbprint.
    pub fn thumbprint(&self) -> String {
        let (x, y) = self.coordinates();
        let mut json = String::with_capacity(160);
        json.push_str("{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"");
        json.push_str(&x);
        json.push_str("\",\"y\":\"");
        json.push_str(&y);
        json.push_str("\"}");
        base64url(&sha256(json.as_bytes()))
    }

    /// Whether this key made `signature` over `message`, as `verify` finds.
    /// One that is not 64 bytes long is nobody's.
    pub fn verify(&self, message: &[u8], signature: &[u8], verify: Verify) -> bool {
        signature
            .try_into()
            .is_ok_and(|signature| verify(&self.0, message, signature))
    }
}
