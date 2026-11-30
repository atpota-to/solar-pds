//! The official signature and key vectors.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_repo::{Curve, KeyError, PublicKey, SigningKey};
use solarpds_testkit::{b64, hex, read_json_vector};

#[test]
fn signature_fixtures() {
    let fixtures = read_json_vector("crypto/signature-fixtures.json");
    let fixtures = fixtures.as_array().unwrap();
    assert_eq!(fixtures.len(), 6);
    let (mut valid, mut invalid) = (0, 0);
    for f in fixtures {
        let comment = f["comment"].as_str().unwrap();
        let message = b64(f["messageBase64"].as_str().unwrap());
        let signature = b64(f["signatureBase64"].as_str().unwrap());
        let key = PublicKey::from_did_key(f["publicKeyDid"].as_str().unwrap()).unwrap();
        let want_curve = match f["algorithm"].as_str().unwrap() {
            "ES256K" => Curve::K256,
            "ES256" => Curve::P256,
            other => panic!("unknown algorithm {other}"),
        };
        assert_eq!(key.curve(), want_curve, "{comment}");
        // Writing the key back out gives the same identifier.
        assert_eq!(
            key.to_did_key(),
            f["publicKeyDid"].as_str().unwrap(),
            "{comment}"
        );

        let ok = key.verify(&message, &signature).is_ok();
        assert_eq!(ok, f["validSignature"].as_bool().unwrap(), "{comment}");
        if ok {
            valid += 1;
            // The same signature must not check out over a different message.
            let mut other = message.clone();
            other[0] ^= 1;
            assert!(key.verify(&other, &signature).is_err(), "{comment}");
        } else {
            invalid += 1;
        }
    }
    // Two valid, two high-S, two DER: the file must exercise all of them.
    assert_eq!((valid, invalid), (2, 4));
}

/// Decodes base58 the slow, obvious way, for the one test vector that gives a
/// private key in it.
fn base58(s: &str) -> Vec<u8> {
    const ALPHABET: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut out: Vec<u8> = vec![];
    for c in s.chars() {
        let mut carry = ALPHABET.find(c).unwrap() as u32;
        for byte in out.iter_mut().rev() {
            carry += u32::from(*byte) * 58;
            *byte = carry as u8;
            carry >>= 8;
        }
        while carry > 0 {
            out.insert(0, carry as u8);
            carry >>= 8;
        }
    }
    out
}

fn base58_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut digits: Vec<u8> = vec![];
    for byte in bytes {
        let mut carry = u32::from(*byte);
        for d in digits.iter_mut().rev() {
            carry += u32::from(*d) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.insert(0, (carry % 58) as u8);
            carry /= 58;
        }
    }
    digits
        .iter()
        .map(|d| char::from(ALPHABET[usize::from(*d)]))
        .collect()
}

#[test]
fn did_key_vectors() {
    let k256 = read_json_vector("crypto/w3c_didkey_K256.json");
    let k256 = k256.as_array().unwrap();
    assert_eq!(k256.len(), 5);
    for v in k256 {
        let secret = hex(v["privateKeyBytesHex"].as_str().unwrap());
        let key = SigningKey::from_bytes(Curve::K256, &secret).unwrap();
        assert_eq!(
            key.public().to_did_key(),
            v["publicDidKey"].as_str().unwrap()
        );
    }
    let p256 = read_json_vector("crypto/w3c_didkey_P256.json");
    let p256 = p256.as_array().unwrap();
    assert_eq!(p256.len(), 1);
    for v in p256 {
        let secret = base58(v["privateKeyBytesBase58"].as_str().unwrap());
        let key = SigningKey::from_bytes(Curve::P256, &secret).unwrap();
        assert_eq!(
            key.public().to_did_key(),
            v["publicDidKey"].as_str().unwrap()
        );
    }
}

#[test]
fn what_we_sign_we_can_verify_and_it_is_low_s() {
    for curve in [Curve::K256, Curve::P256] {
        for seed in 1u8..=40 {
            let key = SigningKey::from_bytes(curve, &[seed; 32]).unwrap();
            let message = [seed, 1, 2, 3];
            let sig = key.sign(&message);
            assert_eq!(sig, key.sign(&message), "signing must be deterministic");
            key.public().verify(&message, &sig).unwrap();
            assert!(key.public().verify(b"other", &sig).is_err());

            // The other valid signature for the same message has S replaced
            // by the curve order minus S. It must be refused.
            let order: [u8; 32] = match curve {
                Curve::K256 => {
                    hex("fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141")
                }
                Curve::P256 => {
                    hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551")
                }
            }
            .try_into()
            .unwrap();
            let mut high = sig;
            let mut borrow = 0i16;
            for i in (0..32).rev() {
                let d = i16::from(order[i]) - i16::from(sig[32 + i]) - borrow;
                borrow = i16::from(d < 0);
                high[32 + i] = (d + 256 * borrow) as u8;
            }
            assert_ne!(high, sig);
            assert!(
                key.public().verify(&message, &high).is_err(),
                "{curve:?} seed {seed}: high-S accepted"
            );
        }
    }
}

#[test]
fn keys_that_must_not_parse() {
    let good = "did:key:zQ3shqwJEJyMBsBXCWyCBpUBMqxcon9oHB7mCvx4sSpMdLJwc";
    assert!(PublicKey::from_did_key(good).is_ok());
    assert_eq!(PublicKey::from_did_key(&good[8..]), Err(KeyError::Encoding));
    assert_eq!(
        PublicKey::from_multikey("QmNotMultibase"),
        Err(KeyError::Encoding)
    );
    assert_eq!(PublicKey::from_multikey("z0OIl"), Err(KeyError::Encoding));
    // An Ed25519 key, which atproto does not use for repos.
    assert_eq!(
        PublicKey::from_did_key("did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"),
        Err(KeyError::UnsupportedCurve)
    );
    // The right curve marker, then a point of the wrong length, and one whose
    // first byte is not a compressed-point tag.
    let mut bytes = base58(&good[9..]);
    assert_eq!(&bytes[..2], &[0xe7, 0x01]);
    let mut short = bytes.clone();
    short.pop();
    assert_eq!(
        PublicKey::from_multikey(&format!("z{}", base58_encode(&short))),
        Err(KeyError::InvalidKey)
    );
    bytes[2] = 0x05;
    assert_eq!(
        PublicKey::from_multikey(&format!("z{}", base58_encode(&bytes))),
        Err(KeyError::InvalidKey)
    );
    // Sanity: the same bytes untouched do parse.
    let untouched = base58(&good[9..]);
    assert!(PublicKey::from_multikey(&format!("z{}", base58_encode(&untouched))).is_ok());
    // Absurdly long input is refused before any decoding is tried. Without
    // that, a megabyte of it would take minutes.
    assert_eq!(
        PublicKey::from_multikey(&format!("z{}", "1".repeat(1_000_000))),
        Err(KeyError::Encoding)
    );
    assert_eq!(
        PublicKey::from_did_key(&format!("did:key:z{}", "Q".repeat(1_000_000))),
        Err(KeyError::Encoding)
    );
    assert_eq!(
        PublicKey::from_multikey(&format!("z{}", "1".repeat(64))),
        Err(KeyError::Encoding)
    );
    // Zero is not a private key.
    assert!(SigningKey::from_bytes(Curve::K256, &[0u8; 32]).is_err());
    assert!(SigningKey::from_bytes(Curve::P256, &[1u8; 31]).is_err());
}
