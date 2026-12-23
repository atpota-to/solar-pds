//! What an app shows to whoever keeps a space to say that it is the app that
//! asks, held against what the reference answers to each, in
//! `tests/vectors/spaces/client-attestation.json`.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{key, never, public, token, value, verify};
use serde_json::{Value, json};
use solarpds_oauth::assertion::{
    AssertionError, Attested, check_attestation, read_attestation, read_keys,
};
use solarpds_oauth::jwt::JwtError;

/// Those the two answer otherwise, and what is wrong with each here, or
/// nothing where this takes one the reference refuses.
const OTHERWISE: [(&str, Option<AssertionError>); 7] = [
    // Two servers' clocks are never quite the same.
    ("nbf ahead", None),
    ("at exp", None),
    ("3 s after exp", None),
    // Each has to be remembered for as long as it is good, or it could be used
    // again, and ten years is too long for that.
    (
        "lives ten years",
        Some(AssertionError::Token(JwtError::Outside("exp"))),
    ),
    // One from the future is one that is used later than it was made for.
    (
        "iat ahead",
        Some(AssertionError::Token(JwtError::Outside("iat"))),
    ),
    // Only ES256 is taken, as for signing in, which is what atproto asks of
    // every client.
    ("ES256K", Some(AssertionError::Token(JwtError::Algorithm))),
    (
        "exp with a fraction",
        Some(AssertionError::Token(JwtError::Number)),
    ),
];

#[test]
fn attestations_are_answered_as_the_reference_answers_them() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/spaces/client-attestation.json"
    );
    let file: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let cases = file["cases"].as_array().unwrap();
    let mut otherwise = 0;
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let ours = check_attestation(
            case["token"].as_str().unwrap(),
            &read_keys(&value(&case["jwks"])).unwrap(),
            file["audience"].as_str().unwrap(),
            case["now"].as_i64().unwrap(),
            verify,
        );
        let theirs = case["accepted"].as_bool().unwrap();
        match OTHERWISE.iter().find(|(there, _)| *there == name) {
            Some((_, why)) => {
                assert_ne!(why.is_none(), theirs, "{name} is listed, the same");
                assert_eq!(ours.as_ref().err(), why.as_ref(), "{name}");
                otherwise += 1;
            }
            None => assert_eq!(ours.is_ok(), theirs, "{name}: {ours:?}"),
        }
        if let Ok(ours) = ours {
            assert_eq!(ours.client_id, file["client_id"], "{name}");
            assert_eq!(
                ours,
                read_attestation(case["token"].as_str().unwrap()).unwrap()
            );
        }
    }
    assert_eq!((cases.len(), otherwise), (CASES, OTHERWISE.len()));
}

/// How many there are.
const CASES: usize = 32;

/// The app of the tests below.
const APP: &str = "https://app.example.com/client.json";
/// Who it asks.
const HOST: &str = "did:plc:hhhhhhhhhhhhhhhhhhhhhhhh#atproto_pds";
/// The time it is.
const NOW: i64 = 1_800_000_000;

/// An attestation with `header` and `claims` over the ones a good one has. A
/// null takes one out.
fn attest(header: &Value, claims: &Value) -> String {
    let over = |mut good: Value, more: &Value| {
        for (name, value) in more.as_object().unwrap() {
            good[name] = value.clone();
        }
        good.as_object_mut()
            .unwrap()
            .retain(|_, value| !value.is_null());
        good.to_string()
    };
    let good = json!({"alg": "ES256", "typ": "atproto-client-attestation+jwt", "kid": "a"});
    let said = json!({
        "iss": APP, "sub": APP, "aud": HOST, "jti": "one", "iat": NOW, "exp": NOW + 60,
    });
    token(&key(1).0, &over(good, header), &over(said, claims))
}

/// What comes of one, with the key that signed it known as `a`.
fn checked(jwt: &str) -> Result<Attested, AssertionError> {
    let keys = [
        ("a".into(), public(&key(1).1)),
        ("b".into(), public(&key(2).1)),
    ];
    check_attestation(jwt, &keys, HOST, NOW, verify)
}

#[test]
fn an_attestation_is_good_for_ten_minutes_at_the_most_and_two_clocks_can_be_apart() {
    let at = |claims: Value| checked(&attest(&json!({}), &claims));
    let good = at(json!({})).unwrap();
    assert_eq!((&*good.client_id, &*good.jti), (APP, "one"));
    assert_eq!((good.iat, good.exp), (Some(NOW), NOW + 60));
    assert_eq!(at(json!({"iat": null})).unwrap().iat, None);
    for (claims, want) in [
        (json!({"exp": NOW - 5}), None),
        (json!({"exp": NOW - 6}), Some("exp")),
        (json!({"exp": NOW + 605}), None),
        (json!({"exp": NOW + 606}), Some("exp")),
        (json!({"exp": i64::MAX}), Some("exp")),
        (json!({"exp": i64::MIN}), Some("exp")),
        (json!({"iat": NOW + 5}), None),
        (json!({"iat": NOW + 6}), Some("iat")),
        (json!({"nbf": NOW + 6}), Some("nbf")),
    ] {
        let want = want.map(|claim| AssertionError::Token(JwtError::Outside(claim)));
        assert_eq!(at(claims.clone()).err(), want, "{claims}");
    }
}

#[test]
fn an_attestation_says_all_it_has_to_or_is_none() {
    for (claims, why) in [
        (json!({"exp": null}), JwtError::Missing("exp")),
        (json!({"exp": "1800000060"}), JwtError::NotATime("exp")),
        (json!({"iat": "1800000000"}), JwtError::NotATime("iat")),
        (json!({"jti": null}), JwtError::Missing("jti")),
        (json!({"jti": ""}), JwtError::Unexpected("jti")),
        (json!({"iss": null}), JwtError::Missing("iss")),
        (json!({"sub": null}), JwtError::Missing("sub")),
        (
            json!({"sub": "https://b.example/"}),
            JwtError::Unexpected("sub"),
        ),
    ] {
        let jwt = attest(&json!({}), &claims);
        let want = Err(AssertionError::Token(why));
        assert_eq!(read_attestation(&jwt), want, "{claims}");
        assert_eq!(checked(&jwt), want, "{claims}");
    }
    for (aud, good) in [
        (json!([HOST]), true),
        (json!(["did:web:other.example", HOST]), true),
        (json!([]), false),
        (json!("did:plc:hhhhhhhhhhhhhhhhhhhhhhhh"), false),
        (Value::Null, false),
    ] {
        let jwt = attest(&json!({}), &json!({"aud": aud}));
        assert_eq!(checked(&jwt).is_ok(), good, "{aud}");
    }
}

/// An assertion made for signing in must be of no use to whoever it is shown
/// to here, and this must not be taken for one there.
#[test]
fn an_assertion_for_signing_in_is_not_an_attestation() {
    for typ in [Value::Null, json!("JWT"), json!("dpop+jwt"), json!(7)] {
        let jwt = attest(&json!({"typ": typ}), &json!({}));
        let want = Err(AssertionError::Token(JwtError::Type));
        assert_eq!(checked(&jwt), want, "{typ}");
        assert_eq!(read_attestation(&jwt), want, "{typ}");
    }
}

#[test]
fn a_signature_is_looked_at_last_and_by_the_one_key_that_is_meant() {
    let keys = |names: &[&str]| -> Vec<_> {
        let public = public(&key(1).1);
        names
            .iter()
            .map(|name| (String::from(*name), public.clone()))
            .collect()
    };
    let old = attest(&json!({}), &json!({"exp": NOW - 60}));
    assert!(check_attestation(&old, &keys(&["a"]), HOST, NOW, never).is_err());
    let unnamed = attest(&json!({"kid": null}), &json!({}));
    let odd = attest(&json!({"kid": 7}), &json!({}));
    let named = attest(&json!({}), &json!({}));
    for (jwt, names, good) in [
        (&unnamed, &["x"][..], true),
        (&unnamed, &["x", "y"], false),
        (&unnamed, &[], false),
        (&odd, &["x"], false),
        (&named, &["x"], false),
        (&named, &["a", "a"], false),
    ] {
        let ours = check_attestation(jwt, &keys(names), HOST, NOW, verify);
        let want = (!good).then_some(AssertionError::UnknownKey);
        assert_eq!(ours.err(), want, "{names:?}");
    }
    let theirs = check_attestation(
        &named,
        &[("a".into(), public(&key(2).1))],
        HOST,
        NOW,
        verify,
    );
    assert_eq!(theirs, Err(AssertionError::Token(JwtError::Signature)));
}
