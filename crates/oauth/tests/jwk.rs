//! Public keys as JSON Web Keys: which are taken, their thumbprints, and
//! signatures by them.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{key, public, value, vectors, verify};
use p256::ecdsa::Signature;
use p256::ecdsa::signature::Signer;
use solarpds_oauth::jwk::{JwkError, Key};
use solarpds_repo::token::{base64url, from_base64url};

#[test]
fn thumbprints_are_the_references() {
    let file = vectors("dpop.json");
    let mut p256 = 0;
    for case in file["thumbprints"].as_array().unwrap() {
        let read = Key::from_jwk(&value(&case["jwk"]));
        if case["jwk"]["crv"] == "P-256" {
            let want = case["sha256_base64url"].as_str().unwrap();
            assert_eq!(read.unwrap().thumbprint(), want, "{}", case["name"]);
            p256 += 1;
        } else {
            assert_eq!(read, Err(JwkError::Kind), "{}", case["name"]);
        }
    }
    assert_eq!(p256, 2);
    let rfc = &file["rfc9449"];
    assert_eq!(
        public(&rfc["jwk"]).thumbprint(),
        rfc["jwk_thumbprint"].as_str().unwrap()
    );
}

#[test]
fn a_thumbprint_does_not_depend_on_what_else_is_said_of_the_key() {
    let (_, jwk) = key(1);
    let mut more = jwk.clone();
    more["alg"] = "RS256".into();
    more["kid"] = "a".into();
    more["use"] = "enc".into();
    more["ext"] = true.into();
    assert_eq!(public(&more).thumbprint(), public(&jwk).thumbprint());
    assert_eq!(public(&more), public(&jwk));
}

#[test]
fn only_a_whole_public_key_on_the_curve_is_taken() {
    let (_, good) = key(1);
    let with = |name: &str, to: serde_json::Value| {
        let mut jwk = good.clone();
        jwk[name] = to;
        Key::from_jwk(&value(&jwk)).map(|_| ())
    };
    let without = |name: &str| {
        let mut jwk = good.clone();
        jwk.as_object_mut().unwrap().remove(name);
        Key::from_jwk(&value(&jwk)).map(|_| ())
    };
    let x = from_base64url(good["x"].as_str().unwrap()).unwrap();
    let text = |bytes: &[u8]| serde_json::Value::from(base64url(bytes));

    assert_eq!(with("x", good["x"].clone()), Ok(()));
    for name in ["kty", "crv"] {
        assert_eq!(without(name), Err(JwkError::Kind), "no {name}");
        assert_eq!(with(name, 1.into()), Err(JwkError::Kind), "{name}");
    }
    assert_eq!(with("kty", "ec".into()), Err(JwkError::Kind));
    assert_eq!(with("crv", "secp256k1".into()), Err(JwkError::Kind));
    // A private key is refused even where the private part says nothing.
    assert_eq!(with("d", text(&[1; 32])), Err(JwkError::Private));
    assert_eq!(with("d", serde_json::Value::Null), Err(JwkError::Private));
    for name in ["x", "y"] {
        assert_eq!(without(name), Err(JwkError::Point), "no {name}");
        assert_eq!(with(name, "".into()), Err(JwkError::Point), "{name}");
        // Swapped for the other, and nought: neither is on the curve.
        let other = if name == "x" { "y" } else { "x" };
        assert_eq!(with(name, good[other].clone()), Err(JwkError::Point));
        assert_eq!(with(name, text(&[0; 32])), Err(JwkError::Point));
        // At or past the size of the field.
        assert_eq!(with(name, text(&[0xff; 32])), Err(JwkError::Point));
    }
    // Another length, and another way to write the same bytes.
    assert_eq!(with("x", text(&x[1..])), Err(JwkError::Point));
    let mut long = vec![0];
    long.extend_from_slice(&x);
    assert_eq!(with("x", text(&long)), Err(JwkError::Point));
    let padded = format!("{}=", good["x"].as_str().unwrap());
    assert_eq!(with("x", padded.into()), Err(JwkError::Point));
    // 43 characters hold two bits more than 32 bytes, which must be nought.
    let mut spelled = good["x"].as_str().unwrap().to_owned();
    let last = spelled.pop().unwrap();
    spelled.push(char::from(last as u8 + 1));
    assert_eq!(with("x", spelled.into()), Err(JwkError::Point));

    for not_an_object in ["1", "null", "\"EC\"", "[]", "{}"] {
        let jwk = solarpds_drisl::from_json(not_an_object.as_bytes()).unwrap();
        assert_eq!(Key::from_jwk(&jwk), Err(JwkError::Kind), "{not_an_object}");
    }
}

#[test]
fn a_key_is_made_again_from_its_coordinates() {
    let (_, jwk) = key(1);
    let public = public(&jwk);
    let (x, y) = public.coordinates();
    assert_eq!(
        (x.as_str(), y.as_str()),
        (jwk["x"].as_str().unwrap(), jwk["y"].as_str().unwrap())
    );
    assert_eq!(Key::from_coordinates(&x, &y), Ok(public));
    assert_eq!(Key::from_coordinates(&y, &x), Err(JwkError::Point));
}

#[test]
fn both_of_the_two_signatures_there_are_for_a_message_check() {
    let (secret, jwk) = key(1);
    let public = public(&jwk);
    let (mut high, mut low) = (0, 0);
    for i in 0..20u8 {
        let message = [i; 40];
        let signature: Signature = secret.sign(&message);
        let (r, s) = signature.split_scalars();
        let twin = Signature::from_scalars(r, -s).unwrap();
        for one in [signature, twin] {
            assert!(public.verify(&message, &one.to_bytes(), verify));
            assert!(!public.verify(b"another", &one.to_bytes(), verify));
            if one.normalize_s().is_some() {
                high += 1;
            } else {
                low += 1;
            }
        }
    }
    assert_eq!((high, low), (20, 20));
}

#[test]
fn a_signature_is_64_bytes_and_neither_half_is_nought() {
    let (secret, jwk) = key(1);
    let public = public(&jwk);
    let signature: Signature = secret.sign(b"message");
    let bytes = signature.to_bytes();
    assert!(public.verify(b"message", &bytes, verify));
    assert!(!public.verify(b"message", signature.to_der().as_bytes(), verify));
    for bad in [&bytes[..63], &[&bytes[..], &[0]].concat(), &[], &[0; 64]] {
        assert!(
            !public.verify(b"message", bad, verify),
            "{} bytes",
            bad.len()
        );
    }
    for half in [0..32, 32..64] {
        let mut bad = bytes.to_vec();
        bad[half].fill(0);
        assert!(!public.verify(b"message", &bad, verify));
    }
}
