//! What the tests of tokens share: the files of vectors, and a way to sign a
//! token.

// Each test file is a program of its own, and none uses all of this.
#![allow(dead_code)]

use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use solarpds_oauth::jwk::Key;
use solarpds_repo::token::base64url;

/// Reads a file from `tests/vectors/oauth`.
pub fn vectors(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/vectors/oauth")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// A piece of a vector file, as the server would have read it.
pub fn value(json: &serde_json::Value) -> solarpds_drisl::Value {
    solarpds_drisl::from_json(json.to_string().as_bytes()).unwrap()
}

/// A key made from one byte, and its public half as a JSON Web Key.
pub fn key(seed: u8) -> (SigningKey, serde_json::Value) {
    let secret = SigningKey::from_slice(&[seed; 32]).unwrap();
    let point = secret.verifying_key().to_encoded_point(false);
    let jwk = serde_json::json!({
        "kty": "EC",
        "crv": "P-256",
        "x": base64url(point.x().unwrap()),
        "y": base64url(point.y().unwrap()),
    });
    (secret, jwk)
}

/// Checks a signature, with the p256 crate. The server has a quicker way.
pub fn verify(point: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool {
    let key = VerifyingKey::from_sec1_bytes(point).unwrap();
    Signature::from_slice(signature).is_ok_and(|signature| key.verify(message, &signature).is_ok())
}

/// Fails the test that has a signature checked where none should be.
pub fn never(_: &[u8; 65], _: &[u8], _: &[u8; 64]) -> bool {
    panic!("a signature was checked")
}

/// The key a JSON Web Key holds.
pub fn public(jwk: &serde_json::Value) -> Key {
    Key::from_jwk(&value(jwk)).unwrap()
}

/// A token with this header and these claims, given as JSON.
pub fn token(secret: &SigningKey, header: &str, claims: &str) -> String {
    let text = format!(
        "{}.{}",
        base64url(header.as_bytes()),
        base64url(claims.as_bytes())
    );
    let signature: Signature = secret.sign(text.as_bytes());
    format!("{text}.{}", base64url(&signature.to_bytes()))
}
