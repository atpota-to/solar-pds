//! Signing keys and signatures, for the two curves atproto uses.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use k256::ecdsa::signature::{Signer, Verifier};
use solarpds_drisl::varint;

/// The two elliptic curves atproto supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Curve {
    /// secp256k1. What the reference implementation generates by default.
    K256,
    /// NIST P-256, also called secp256r1.
    P256,
}

impl Curve {
    /// The multicodec number that marks a public key of this curve.
    const fn multicodec(self) -> u64 {
        match self {
            Curve::K256 => 0xe7,
            Curve::P256 => 0x1200,
        }
    }
}

/// Why a key could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// Not `did:key:` or a `z` followed by base58.
    Encoding,
    /// A curve other than the two supported.
    UnsupportedCurve,
    /// The bytes are not a valid key for the curve.
    InvalidKey,
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            KeyError::Encoding => "key is not in multikey form",
            KeyError::UnsupportedCurve => "key is for an unsupported curve",
            KeyError::InvalidKey => "key bytes are not valid for the curve",
        })
    }
}

impl core::error::Error for KeyError {}

/// A signature that did not check out. Deliberately carries no detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadSignature;

impl fmt::Display for BadSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("signature is not valid")
    }
}

impl core::error::Error for BadSignature {}

/// The longest multikey string accepted, in bytes.
const MAX_MULTIKEY_LEN: usize = 64;

const BASE58: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// Decodes base58 in the Bitcoin alphabet. Keys are short, so the simple
/// quadratic method is fine.
fn base58_decode(s: &str) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    for c in s.bytes() {
        let mut carry = u32::try_from(BASE58.iter().position(|a| *a == c)?).ok()?;
        for byte in out.iter_mut().rev() {
            carry += u32::from(*byte) * 58;
            // Truncation is the point: keep the low byte, carry the rest.
            *byte = carry as u8;
            carry >>= 8;
        }
        while carry > 0 {
            out.insert(0, carry as u8);
            carry >>= 8;
        }
    }
    // Each leading '1' stands for a leading zero byte.
    let zeros = s.bytes().take_while(|c| *c == b'1').count();
    let mut result = alloc::vec![0u8; zeros];
    result.extend_from_slice(&out);
    Some(result)
}

fn base58_encode(bytes: &[u8]) -> String {
    let mut digits: Vec<u8> = Vec::new();
    for byte in bytes {
        let mut carry = u32::from(*byte);
        for digit in digits.iter_mut().rev() {
            carry += u32::from(*digit) << 8;
            // The remainder of a division by 58 always fits in a byte.
            *digit = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.insert(0, (carry % 58) as u8);
            carry /= 58;
        }
    }
    let zeros = bytes.iter().take_while(|b| **b == 0).count();
    let mut out = String::with_capacity(zeros + digits.len());
    for _ in 0..zeros {
        out.push('1');
    }
    for digit in digits {
        out.push(
            BASE58
                .get(usize::from(digit))
                .copied()
                .map_or('1', char::from),
        );
    }
    out
}

/// A public key, used to check signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicKey {
    /// A secp256k1 key.
    K256(k256::ecdsa::VerifyingKey),
    /// A P-256 key.
    P256(p256::ecdsa::VerifyingKey),
}

impl PublicKey {
    /// Reads a key in multikey form: `z`, then base58 of a curve marker and
    /// the 33-byte compressed point. This is what DID documents carry.
    pub fn from_multikey(s: &str) -> Result<PublicKey, KeyError> {
        // A key for either curve is 48 or 49 characters. Refusing anything
        // much longer keeps a huge string away from the base58 decoder,
        // whose work grows with the square of the length.
        if s.len() > MAX_MULTIKEY_LEN {
            return Err(KeyError::Encoding);
        }
        let body = s.strip_prefix('z').ok_or(KeyError::Encoding)?;
        let bytes = base58_decode(body).ok_or(KeyError::Encoding)?;
        let (codec, n) = varint::read(&bytes).ok_or(KeyError::Encoding)?;
        let point = bytes.get(n..).ok_or(KeyError::Encoding)?;
        let curve = if codec == Curve::K256.multicodec() {
            Curve::K256
        } else if codec == Curve::P256.multicodec() {
            Curve::P256
        } else {
            return Err(KeyError::UnsupportedCurve);
        };
        // Only the compressed form is allowed: a tag of 2 or 3, then the
        // 32-byte x coordinate. The curve library would also take other
        // forms of the same length, so the tag is checked here.
        if point.len() != 33 || !matches!(point.first(), Some(2 | 3)) {
            return Err(KeyError::InvalidKey);
        }
        match curve {
            Curve::K256 => k256::ecdsa::VerifyingKey::from_sec1_bytes(point).map(PublicKey::K256),
            Curve::P256 => p256::ecdsa::VerifyingKey::from_sec1_bytes(point).map(PublicKey::P256),
        }
        .map_err(|_| KeyError::InvalidKey)
    }

    /// Reads a key written as a `did:key:` identifier.
    pub fn from_did_key(s: &str) -> Result<PublicKey, KeyError> {
        Self::from_multikey(s.strip_prefix("did:key:").ok_or(KeyError::Encoding)?)
    }

    /// Which curve the key is on.
    pub fn curve(&self) -> Curve {
        match self {
            PublicKey::K256(_) => Curve::K256,
            PublicKey::P256(_) => Curve::P256,
        }
    }

    /// The key in multikey form.
    pub fn to_multikey(&self) -> String {
        let mut bytes = Vec::with_capacity(35);
        varint::write(self.curve().multicodec(), &mut bytes);
        match self {
            PublicKey::K256(k) => bytes.extend_from_slice(k.to_encoded_point(true).as_bytes()),
            PublicKey::P256(k) => bytes.extend_from_slice(k.to_encoded_point(true).as_bytes()),
        }
        let mut out = String::from("z");
        out.push_str(&base58_encode(&bytes));
        out
    }

    /// The key as a `did:key:` identifier.
    pub fn to_did_key(&self) -> String {
        let mut out = String::from("did:key:");
        out.push_str(&self.to_multikey());
        out
    }

    /// Checks `signature` over `message`.
    ///
    /// The message is hashed with SHA-256 first. The signature must be the
    /// 64-byte compact form and must be the low-S one of the two that exist
    /// for any message, as atproto requires for signed data. That rule is
    /// enforced here for both curves and does not rely on the curve library
    /// doing it.
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<(), BadSignature> {
        match self {
            PublicKey::K256(key) => {
                let sig =
                    k256::ecdsa::Signature::from_slice(signature).map_err(|_| BadSignature)?;
                if sig.normalize_s().is_some() {
                    return Err(BadSignature);
                }
                key.verify(message, &sig).map_err(|_| BadSignature)
            }
            PublicKey::P256(key) => {
                let sig =
                    p256::ecdsa::Signature::from_slice(signature).map_err(|_| BadSignature)?;
                if sig.normalize_s().is_some() {
                    return Err(BadSignature);
                }
                key.verify(message, &sig).map_err(|_| BadSignature)
            }
        }
    }
}

/// A private key, used to sign commits.
///
/// Signing is deterministic (RFC 6979): the same key and message always give
/// the same signature, and no random number generator is needed.
#[derive(Clone)]
pub enum SigningKey {
    /// A secp256k1 key.
    K256(k256::ecdsa::SigningKey),
    /// A P-256 key.
    P256(p256::ecdsa::SigningKey),
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print key material.
        write!(f, "SigningKey({:?}, ..)", self.public().curve())
    }
}

impl SigningKey {
    /// Builds a key from its 32 secret bytes.
    pub fn from_bytes(curve: Curve, bytes: &[u8]) -> Result<SigningKey, KeyError> {
        // The curve library pads short input. A key of the wrong length is
        // more likely a mistake than a key, so it is refused here.
        if bytes.len() != 32 {
            return Err(KeyError::InvalidKey);
        }
        match curve {
            Curve::K256 => k256::ecdsa::SigningKey::from_slice(bytes).map(SigningKey::K256),
            Curve::P256 => p256::ecdsa::SigningKey::from_slice(bytes).map(SigningKey::P256),
        }
        .map_err(|_| KeyError::InvalidKey)
    }

    /// The curve the key is on.
    pub fn curve(&self) -> Curve {
        self.public().curve()
    }

    /// The 32 secret bytes, which [`SigningKey::from_bytes`] takes back.
    /// This is the key itself: whoever has these bytes can sign as the
    /// account.
    pub fn to_bytes(&self) -> [u8; 32] {
        match self {
            SigningKey::K256(k) => k.to_bytes().into(),
            SigningKey::P256(k) => k.to_bytes().into(),
        }
    }

    /// The matching public key.
    pub fn public(&self) -> PublicKey {
        match self {
            SigningKey::K256(k) => PublicKey::K256(*k.verifying_key()),
            SigningKey::P256(k) => PublicKey::P256(*k.verifying_key()),
        }
    }

    /// Signs `message`: SHA-256, then ECDSA, giving the 64-byte compact form
    /// with low S.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        match self {
            SigningKey::K256(key) => {
                let sig: k256::ecdsa::Signature = key.sign(message);
                sig.normalize_s().unwrap_or(sig).to_bytes().into()
            }
            SigningKey::P256(key) => {
                let sig: p256::ecdsa::Signature = key.sign(message);
                sig.normalize_s().unwrap_or(sig).to_bytes().into()
            }
        }
    }
}

/// The `#atproto` key a DID document gives, if it gives one this code can
/// read: that of the first verification method whose id is `#atproto` or
/// the document's own id followed by `#atproto`.
pub fn atproto_key(doc: &solarpds_drisl::Value) -> Option<PublicKey> {
    use solarpds_drisl::Value;
    let Some(Value::Array(methods)) = doc.get("verificationMethod") else {
        return None;
    };
    let own = match doc.get("id") {
        Some(Value::Text(id)) => Some(id.as_str()),
        _ => None,
    };
    // The first method so named is the one, as the reference and indigo
    // take it: if it has no key this code can read, the document has none,
    // whatever a later method holds.
    let method = methods.iter().find(|method| match method.get("id") {
        Some(Value::Text(id)) => {
            id == "#atproto" || own.is_some_and(|own| id.strip_suffix("#atproto") == Some(own))
        }
        _ => false,
    })?;
    match method.get("publicKeyMultibase") {
        Some(Value::Text(key)) => PublicKey::from_multikey(key).ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base58_round_trip() {
        for bytes in [&b""[..], b"\0", b"\0\0abc", b"hello world", &[0xff; 40]] {
            let s = base58_encode(bytes);
            assert_eq!(base58_decode(&s).unwrap(), bytes, "{s}");
        }
        // Known answers from the Bitcoin test vectors.
        assert_eq!(base58_encode(b"hello world"), "StV1DL6CwTryKyV");
        assert_eq!(base58_encode(&[0, 0, 0x28, 0x7f, 0xb4, 0xcd]), "11233QC4");
        // Characters outside the alphabet: zero, capital O, capital I, lowercase l.
        for bad in ["0", "O", "I", "l", "ab cd"] {
            assert!(base58_decode(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn signing_key_debug_hides_the_key() {
        let key = SigningKey::from_bytes(Curve::K256, &[7u8; 32]).unwrap();
        assert_eq!(alloc::format!("{key:?}"), "SigningKey(K256, ..)");
    }
}
