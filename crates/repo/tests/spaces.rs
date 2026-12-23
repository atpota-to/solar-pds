//! What spaces ask of keys and of service tokens: signatures that other
//! servers and browsers make, and tokens that must not pass for another kind.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use solarpds_repo::token::{
    TokenError, base64url, sign_service, verify_service, verify_service_either,
};
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_testkit::{Rng, b64, hex, read_json_vector};

/// How many points each curve has, which is what S counts up to.
const K256_ORDER: &str = "fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141";
const P256_ORDER: &str = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551";

/// The other of the two signatures that say the same: S from the other end.
fn other_s(curve: Curve, signature: &[u8; 64]) -> [u8; 64] {
    let order = hex(match curve {
        Curve::K256 => K256_ORDER,
        Curve::P256 => P256_ORDER,
    });
    let (mut out, mut borrow) = (*signature, 0);
    for i in (0..32).rev() {
        let left = i32::from(order[i]) - i32::from(signature[32 + i]) - borrow;
        borrow = i32::from(left < 0);
        out[32 + i] = left.rem_euclid(256) as u8;
    }
    assert_eq!(borrow, 0);
    out
}

fn key(rng: &mut Rng, curve: Curve) -> SigningKey {
    SigningKey::from_bytes(curve, &rng.bytes(32)).unwrap()
}

#[test]
fn the_high_s_signature_is_taken_only_where_it_is_asked_for() {
    let mut rng = Rng::new(1);
    for curve in [Curve::K256, Curve::P256] {
        for len in [0, 1, 32, 200] {
            let (ours, other) = (key(&mut rng, curve), key(&mut rng, curve).public());
            let public = ours.public();
            let message = rng.bytes(len);
            let low = ours.sign(&message);
            let high = other_s(curve, &low);
            assert!(public.verify(&message, &low).is_ok());
            assert!(public.verify(&message, &high).is_err());
            for signature in [low, high] {
                assert!(public.verify_either(&message, &signature).is_ok());
                // It is still a signature, over this message and by this key.
                assert!(other.verify_either(&message, &signature).is_err());
                let longer = [&message[..], b"x"].concat();
                assert!(public.verify_either(&longer, &signature).is_err());
                for at in (0..64).step_by(3) {
                    let mut changed = signature;
                    changed[at] ^= 1 << rng.below(8);
                    assert!(public.verify_either(&message, &changed).is_err(), "{at}");
                }
                for cut in [0, 31, 32, 63] {
                    let cut = &signature[..cut];
                    assert!(public.verify_either(&message, cut).is_err());
                }
            }
            for half in [0..32, 32..64] {
                let mut zero = low;
                zero[half].fill(0);
                assert!(public.verify_either(&message, &zero).is_err());
            }
            assert!(public.verify_either(&message, &[0xff; 64]).is_err());
        }
    }
}

/// atproto's own cases: a high S is the only one of its faults that is let by.
#[test]
fn a_signature_in_another_encoding_is_not_taken() {
    let (mut taken, mut refused) = (0, 0);
    for case in read_json_vector("crypto/signature-fixtures.json")
        .as_array()
        .unwrap()
    {
        let public = PublicKey::from_did_key(case["publicKeyDid"].as_str().unwrap()).unwrap();
        let message = b64(case["messageBase64"].as_str().unwrap());
        let signature = b64(case["signatureBase64"].as_str().unwrap());
        let ok = public.verify_either(&message, &signature).is_ok();
        let comment = case["comment"].as_str().unwrap();
        assert_eq!(ok, !comment.contains("DER"), "{comment}");
        *(if ok { &mut taken } else { &mut refused }) += 1;
    }
    assert_eq!((taken, refused), (4, 2));
}

const CLAIMS: &[u8] = br#"{"iss":"did:web:example.com"}"#;

#[test]
fn another_servers_service_token_may_have_the_high_s_signature() {
    let mut rng = Rng::new(2);
    for curve in [Curve::K256, Curve::P256] {
        let (ours, other) = (key(&mut rng, curve), key(&mut rng, curve).public());
        let public = ours.public();
        let low = sign_service(CLAIMS, &ours);
        let (signed, _) = low.rsplit_once('.').unwrap();
        let high = other_s(curve, &ours.sign(signed.as_bytes()));
        let high = format!("{signed}.{}", base64url(&high));
        assert_ne!(low, high);
        assert_eq!(verify_service(&low, &public).unwrap(), CLAIMS);
        assert_eq!(
            verify_service(&high, &public),
            Err(TokenError::BadSignature)
        );
        for token in [&low, &high] {
            assert_eq!(verify_service_either(token, &public).unwrap(), CLAIMS);
            let refused = verify_service_either(token, &other);
            assert_eq!(refused, Err(TokenError::BadSignature));
        }
    }
}

/// A token that a space is asked for or read with is signed with the same key
/// as a service token, and says who by in the same claim.
#[test]
fn a_spaces_token_does_not_pass_for_a_service_token() {
    let mut rng = Rng::new(3);
    let ours = key(&mut rng, Curve::K256);
    let token = |typ: &str| {
        let header = format!(r#"{{"typ":"{typ}","alg":"ES256K"}}"#);
        let signed = format!("{}.{}", base64url(header.as_bytes()), base64url(CLAIMS));
        let signature = ours.sign(signed.as_bytes());
        format!("{signed}.{}", base64url(&signature))
    };
    for typ in [
        "atproto-space-delegation+jwt",
        "atproto-space-credential+jwt",
        "atproto-client-attestation+jwt",
    ] {
        for verify in [verify_service, verify_service_either] {
            let refused = verify(&token(typ), &ours.public());
            assert_eq!(refused, Err(TokenError::Malformed), "{typ}");
        }
    }
    for verify in [verify_service, verify_service_either] {
        assert_eq!(verify(&token("JWT"), &ours.public()).unwrap(), CLAIMS);
    }
}

/// The same of every good one that the reference made.
#[test]
fn the_references_space_tokens_do_not_pass_for_service_tokens() {
    let mut seen = 0;
    for case in read_json_vector("../spaces/tokens.json")["cases"]
        .as_array()
        .unwrap()
    {
        if case["accepted"] != true {
            continue;
        }
        let token = case["token"].as_str().unwrap();
        for public in case["did_keys"].as_array().unwrap() {
            let public = PublicKey::from_did_key(public.as_str().unwrap()).unwrap();
            for verify in [verify_service, verify_service_either] {
                assert_eq!(verify(token, &public), Err(TokenError::Malformed));
            }
        }
        seen += 1;
    }
    assert_eq!(seen, 79);
}
